#!/usr/bin/env python3
"""Writes linedream/src/futural.rt from LineDream/fonts/futural.json.

Rattle has no include_bytes! or include_str!, so the default font is built in as a string constant.
Other fonts are read at run time with Font::load.
"""
import json
import pathlib

here = pathlib.Path(__file__).resolve().parent
source = here.parent.parent / 'LineDream' / 'fonts' / 'futural.json'
target = here.parent / 'linedream' / 'src' / 'futural.rt'

text = source.read_text().strip()
json.loads(text)
assert '"' not in text and '\\' not in text

target.write_text(f'''// Generated from LineDream/fonts/futural.json by rattle/tools/embed_font.py. Do not edit.
// Hershey "futural" (Futura Light), the default font. See LineDream/fonts/LICENSE.

pub const FUTURAL: &str = "{text}";
''')
print(f'wrote {target}')
