# /// script
# requires-python = "==3.12.*"
# dependencies = ["torch==2.16.0", "transformers==4.57.0", "onnx==1.24.0", "onnxruntime==1.32.0"]
# ///
"""From repo root: uv run tools/giga-embeddings/convert.py. Never deletes sources."""
import json
import os
import re
import tempfile
from pathlib import Path
import shutil
import subprocess

import numpy as np
import onnx
from onnx import helper as h, numpy_helper as nh, TensorProto as T
import onnxruntime as ort
import torch
from transformers import AutoModel, AutoTokenizer

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / 'models/giga-embeddings'
SRC = OUT / 'source'
REV = '1763d603adac8057bd6482a708001b0ed2e0a903'
URL = f'https://huggingface.co/ai-sage/Giga-Embeddings-instruct-480M-0826/resolve/{REV}/'
SRC.mkdir(parents=True, exist_ok=True)
for name in ('model.safetensors', 'config.json', 'tokenizer_config.json', 'tokenizer.json',
             'special_tokens_map.json', 'configuration_gigarembed.py', 'modeling_gigarembed.py'):
    path = SRC / name
    if not path.exists():
        subprocess.run(['curl', '-fsSL', '--retry', '3', URL + name, '-o', str(path)+'.part'], check=True)
        Path(str(path)+'.part').replace(path)

# The pinned local HF wrapper disables causal masking in every layer.
tok = AutoTokenizer.from_pretrained(SRC, local_files_only=True)
model = AutoModel.from_pretrained(SRC, trust_remote_code=True, local_files_only=True,
                                  dtype=torch.float32, attn_implementation='eager').eval()
assert all(not layer.self_attn.is_causal for layer in model.layers)
texts = ['Instruct: Given a query, retrieve relevant passages\nQuery: Где столица России?',
         'Москва — столица Российской Федерации.', 'Париж — столица Франции.']
batch = tok(texts, padding=True, return_tensors='pt')
mask = batch.attention_mask.unsqueeze(-1)
with torch.no_grad():
    hidden = model(input_ids=batch.input_ids, attention_mask=batch.attention_mask).last_hidden_state
    ref = torch.nn.functional.normalize((hidden * mask).sum(1) / mask.sum(1), dim=-1)
assert (mask == 0).any() and torch.isfinite(ref).all()

# Dynamic, unpadded single sequence. External data avoids protobuf's 2 GiB cap.
nodes, params = [], []
weights = (SRC / 'encoder.data').open('wb')

def const(x):
    name = f'p{len(params)}'
    t = nh.from_array(np.asarray(x), name)
    if len(t.raw_data) > 256:
        onnx.external_data_helper.set_external_data(t, 'encoder.data', offset=weights.tell(), length=len(t.raw_data))
        weights.write(t.raw_data)
        t.ClearField('raw_data')
    params.append(t)
    return name

def op(kind, *args, **attrs):
    out = f'x{len(nodes)}'
    nodes.append(h.make_node(kind, list(args), [out], **attrs))
    return out

def linear(x, layer):
    return op('MatMul', x, const(layer.weight.detach().numpy().T.copy()))

def norm(x, layer):
    ms = op('ReduceMean', op('Mul', x, x), axes=[-1], keepdims=1)
    rms = op('Sqrt', op('Add', ms, const(np.float32(1e-6))))
    return op('Mul', op('Div', x, rms), const(layer.weight.detach().numpy()))

def heads(x, proj, n, scale=None):
    y = op('Reshape', linear(x, proj), const([-1, n, 64]))
    if scale is not None:
        y = norm(y, scale)
        swapped = op('Gather', y, const(list(range(32,64))+list(range(32))), axis=2)
        y = op('Add', op('Mul', y, 'cosine'), op('Mul', swapped, 'signed_sine'))
    y = op('Transpose', y, perm=[1,0,2])
    if n == 8:
        y = op('Gather', y, const(np.repeat(np.arange(8),2)), axis=0)
    return y

x = op('Gather', const(model.embed_tokens.weight.detach().numpy()), 'ids', axis=0)
for layer in model.layers:
    a, mlp = layer.self_attn, layer.mlp
    y = norm(x, layer.input_layernorm)
    q = heads(y, a.q_proj, 16, a.q_norm)
    k = heads(y, a.k_proj, 8, a.k_norm)
    v = heads(y, a.v_proj, 8)
    scores = op('MatMul', q, op('Transpose', k, perm=[0,2,1]))
    probs = op('Softmax', op('Mul', scores, const(np.float32(0.125))), axis=-1)
    ctx = op('Transpose', op('MatMul', probs, v), perm=[1,0,2])
    x = op('Add', x, linear(op('Reshape', ctx, const([-1,1024])), a.o_proj))
    y = norm(x, layer.post_attention_layernorm)
    gate = linear(y, mlp.gate_proj)
    up = op('Mul', op('Mul', gate, op('Sigmoid', gate)), linear(y, mlp.up_proj))
    x = op('Add', x, linear(up, mlp.down_proj))
x = norm(x, model.norm)
weights.close()
vi = h.make_tensor_value_info
graph = h.make_graph(nodes, 'encoder', [vi('ids', T.INT64, ['s']), vi('cosine', T.FLOAT, ['s',1,64]),
                     vi('signed_sine', T.FLOAT, ['s',1,64])], [vi(x,T.FLOAT,['s',1024])], params)
path = SRC / 'encoder.onnx'
onnx.save(h.make_model(graph, opset_imports=[h.make_opsetid('',17)], ir_version=9), path)
onnx.checker.check_model(str(path))
session = ort.InferenceSession(str(path), providers=['CPUExecutionProvider'])
for text, target in zip(texts, ref.numpy(), strict=True):
    ids = np.array(tok(text).input_ids, dtype=np.int64)
    angles = np.arange(len(ids))[:,None,None] * 10000.**(-np.arange(32)/32.)
    angles = np.tile(angles,(1,1,2)).astype('f')
    sine = np.sin(angles)
    sine[:,:,:32] *= -1
    out, = session.run(None, {'ids':ids,'cosine':np.cos(angles),'signed_sine':sine})
    mean = out.mean(0)
    cos = mean @ target / (np.linalg.norm(mean)*np.linalg.norm(target))
    print('ONNX vs HF:', len(ids), cos)
    if not cos > .9999:
        raise ValueError('ONNX parity failed')
del session
cli = SRC / 'bin/onnx2burn'
if not cli.exists():
    subprocess.run(['cargo','install','burn-onnx','--version','0.22.0','--bin','onnx2burn','--root',SRC,'--locked'],check=True)
subprocess.run([cli,'--no-development',path,SRC],check=True)
# Keep only the generated graph. Default embeds an absolute path and panics on I/O.
code = (SRC/'encoder.rs').read_text()
code = '// Generated by tools/giga-embeddings/convert.py via burn-onnx 0.22.0.\n' + code.split('\n',1)[1]
code = code[:code.index('extern crate std;')] + code[code.index('impl Model {\n    #[allow(unused_variables)]'):]
for imp in ['burn::tensor::Bytes','burn_store::BurnpackStore','burn_store::ModuleSnapshot']:
    code = code.replace(f'use {imp};\n','')
rust = ROOT/'crates/jarvis-core/src/embeddings/encoder.rs'
rust.write_text(code)
subprocess.run(['rustfmt','--edition','2024',rust],check=True)
# Apply the same precision boundaries to every regenerated Burn graph.
code = rust.read_text()
code, n = re.subn(r'self\.(linear\d+)\.forward\(', r'super::project(&self.\1, ', code)
lookup = 'constant1_out1.take::<1, 2>(0, indices)'
if n != 28 * 7 or code.count(lookup) != 1:
    raise ValueError('unexpected encoder graph; check mixed precision boundaries')
rust.write_text(code.replace(lookup, lookup + '.cast(burn::tensor::DType::F32)'))
subprocess.run(['rustfmt','--edition','2024',rust],check=True)
(SRC/'reference.json').write_text(json.dumps(ref.tolist()))
with tempfile.TemporaryDirectory(dir=OUT) as stage:
    candidate = Path(stage) / 'encoder.bpk'
    env = dict(os.environ, JARVIS_FP16_SOURCE=str(SRC), JARVIS_FP16_OUTPUT=str(candidate))
    subprocess.run(['cargo', 'test', '-p', 'jarvis-core', '--lib',
                    'embeddings::tests::mixed_precision_roundtrip', '--', '--ignored', '--exact'],
                   cwd=ROOT, env=env, check=True)
    shutil.copyfile(SRC / 'tokenizer.json', OUT / 'tokenizer.json')
    shutil.copyfile(SRC / 'reference.json', Path(__file__).with_name('reference.json'))
    candidate.replace(OUT / 'encoder.bpk')
