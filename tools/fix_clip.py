#!/usr/bin/env python3
# -*- coding: utf-8 -*-
import re
from pathlib import Path

p = Path("src/ui.rs")
s = p.read_text()
n = 0

def sub(pat, rep, flags=0):
    global s, n
    s, k = re.subn(pat, rep, s, flags=flags)
    n += k

# 1. Круглая маска на контейнерах реактора — главный виновник обрезки.
sub(r'\.rounded\(px\(radius\)\)\s*\.opacity\(quiet_opacity\)\s*\.overflow_hidden\(\)',
    '.opacity(quiet_opacity)')
sub(r'\.rounded\(px\(radius\)\)\s*\.opacity\(lit_opacity\)\s*\.overflow_hidden\(\)',
    '.opacity(lit_opacity)')

# 2. Декоративное кольцо по кругу — тоже подчёркивало «обрезку».
sub(r'\.child\(\s*div\(\)\s*\.absolute\(\)\s*\.inset\(px\(-2\.\)\)\s*\.rounded\(px\(radius \+ 2\.\)\)\s*\.border_1\(\)\s*\.border_color\(s\.hairline\),?\s*\)', '')
sub(r'let radius = reactor_size \* 0\.5;\s*', '')

# 3. Шкалы «УРОВЕНЬ»/«ГОРЕНИЕ» — убрать (освобождают ~50 px по высоте).
sub(r'\.child\(self\.render_meters\(layout,\s*cx\)\)\s*', '')
sub(r'/// Ширина блока шкал\.\s*meter_w:\s*f32,\s*', '')
sub(r'meter_w:\s*\(380\.0\s*\*\s*scale\)\.clamp\(240\.,\s*1100\.\),\s*', '')
sub(r'/// Шкалы уровня.*?(?=//[^\n]*\n\s*// Док)', '', re.S)

# 4. Плотнее колонка: реактор помещается по высоте без упора в край.
sub(r'gap:\s*2\.0\s*\*\s*scale,', 'gap: 1.6 * scale,')
sub(r'pad_top:\s*2\.2\s*\*\s*scale,', 'pad_top: 1.6 * scale,')

# 5. IRONHEART из шапки (просил ранее).
sub(r'\.child\(\s*div\(\)(?:(?!\.child\(\s*div\(\)).)*?\.child\("IRONHEART"\),?\s*\)\s*', '', re.S)

# 6. Крупный крестик закрытия и удаления задач.
sub(r'(Button::new\("close-sheet"\)\s*\.ghost\(\))\s*\.xsmall\(\)\s*\.icon\(IconName::CircleX\)',
    r'\1\n                         .icon(gpui_kit::component::Icon::new(IconName::Close).with_size(px(22.)))')
sub(r'(\.ghost\(\))\s*\.xsmall\(\)\s*\.icon\(IconName::CircleX\)',
    r'\1\n                         .icon(gpui_kit::component::Icon::new(IconName::Close).with_size(px(16.)))')

p.write_text(s)
print(f"src/ui.rs: {n} правок")
