#!/usr/bin/env python3
# -*- coding: utf-8 -*-
import re
from pathlib import Path

# ---------- core3d: тест-превью сырого кадра ----------
p = Path("src/core3d.rs")
s = p.read_text()
if "fn preview_disk" not in s:
    s += '''
#[cfg(test)]
mod preview_test {
    #[test]
    fn preview_disk() {
        super::render_preview("reactor_preview.png", 0.0).expect("preview");
        println!("saved reactor_preview.png");
    }
}
'''
    p.write_text(s)
    print("core3d: тест preview_disk добавлен")

# ---------- ui: страховка от сжатия и остатков маски ----------
p = Path("src/ui.rs")
s = p.read_text()
n = 0

def sub(pat, rep, flags=0):
    global s, n
    s, k = re.subn(pat, rep, s, flags=flags)
    n += k

# Остатки круглой маски на контейнерах реактора (если ещё есть).
sub(r'\.rounded\(px\(radius\)\)\s*', '')
sub(r'\.overflow_hidden\(\)\s*(?=\.child\(\s*img\(core3d::source)', '')
sub(r'\.child\(\s*div\(\)\s*\.absolute\(\)\s*\.inset\(px\(-2\.\)\)\s*\.rounded\(px\(radius \+ 2\.\)\)\s*\.border_1\(\)\s*\.border_color\(s\.hairline\),?\s*\)', '')
sub(r'let radius = reactor_size \* 0\.5;\s*', '')

# Ничего в колонке не сжимается: реактор сохраняет полный квадрат,
# кадр Contain всегда виден целиком.
sub(r'(\.w\(px\(reactor_size\)\)\s*\.h\(px\(reactor_size\)\))', r'\1\n                 .flex_shrink_0()')
sub(r'(div\(\)\s*\.text_size\(px\(layout\.label\)\))', r'div()\n                 .flex_shrink_0()\n                 .text_size(px(layout.label))')
sub(r'(\.max_w\(rems\(30\.\)\))', r'\1\n                     .flex_shrink_0()')
sub(r'(fn render_dock\([\s\S]{0,220}?h_flex\(\)\s*\.items_center\(\))', r'\1\n         .flex_shrink_0()')

p.write_text(s)
print(f"ui: {n} правок")
