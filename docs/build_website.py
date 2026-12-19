import ast
import datetime
import json
import pathlib
from importlib import metadata

import pdoc
import re
import os
import shutil
from pygments import highlight as pyg_highlight
from pygments.lexers import python as python_lexer
from pygments.formatters import html
from bs4 import BeautifulSoup, Tag

build_folder = 'public'  # not 'build': pip install . leaves setuptools artifacts there
bf = pathlib.Path(build_folder)
sf = pathlib.Path(pathlib.Path(__file__).parent, 'source')

BUILD_FOLDER = str(bf)
SOURCE_FOLDER = str(sf)

# theme from https://www.designbombs.com/freebie/prism/

t_p = pathlib.Path(SOURCE_FOLDER, 'templates')
pdoc.render_helpers.formatter = html.HtmlFormatter(style='material')

formatter = html.HtmlFormatter(style='material')

def _highlight(src):
	'''Custom code highlighter'''
	lexer = python_lexer.Python3Lexer()
	formatter = html.HtmlFormatter(cssclass='highlight', style='material')
	output = pyg_highlight(src, lexer, formatter)
	return output

pdoc.render.configure(template_directory=t_p, docformat='numpy')
p = pdoc.pdoc('LineDream')

build_url = f'http://localhost:63342/LineDream/docs/{BUILD_FOLDER}/'
current_running_dir = pathlib.Path(os.getcwd())
if current_running_dir.parts[-1] != 'docs':
	build_url = f'http://localhost:63342/LineDream/{BUILD_FOLDER}/'

# root = 'https://linedream.marcrleonard.com/'
root = None
if not root:
	root = os.getenv('linedream_site', None) or build_url

print(f'URL Root: {root}')

# Use BS to swizzle the names and tags
_docs_soup = BeautifulSoup(p)

_title = _docs_soup.find('h2', text='API Documentation')
_title.name = 'h3'
_title.string.replace_with('Table of Contents')

nav = _docs_soup.find('nav')
nav.name = 'div'

docs = _docs_soup.find('main')
docs.name = 'div'

# pdoc links the Canvas repr to BaseCanvas, which isn't documented on the page; drop links with no target
_doc_ids = {t['id'] for t in docs.find_all(id=True)}
for a in docs.select('a[href^="#"]'):
	if a['href'][1:] not in _doc_ids:
		a.unwrap()

#######


from jinja2 import Environment, PackageLoader, FileSystemLoader, select_autoescape
env = Environment(
    loader = PackageLoader('source', 'templates'),
    # loader = FileSystemLoader(t_path),
    autoescape=select_autoescape()
)

os.makedirs(BUILD_FOLDER, exist_ok=True)

def _round_svg_floats(svg):
	'''Trim coordinates to one decimal place. Keeps generated SVGs (some are inlined) small.'''
	return re.sub(r'(\d+\.\d)\d+', r'\1', svg)

def build_gallery():
	'''Run each sketch in source/gallery and collect its rendered SVG, highlighted code and metadata.'''
	from LineDream import Canvas

	gallery_src = pathlib.Path(SOURCE_FOLDER, 'gallery')
	gallery_dst = pathlib.Path(BUILD_FOLDER, 'static', 'gallery')
	os.makedirs(gallery_dst, exist_ok=True)

	pieces = []
	for sketch in sorted(gallery_src.glob('*.py')):
		src = sketch.read_text()
		module = ast.parse(src)
		docstring = ast.get_docstring(module) or ''
		title, _, description = docstring.partition('\n')

		# Strip the docstring so the displayed code starts at the imports
		body = src
		if docstring:
			body = '\n'.join(src.splitlines()[module.body[0].end_lineno:]).strip() + '\n'

		save_match = re.search(r'Canvas\.save\(["\'](.+?)["\']\)', body)
		if not save_match:
			raise Exception(f'{sketch.name} must end with Canvas.save("<name>.svg")')
		filename = save_match.group(1)

		Canvas.flush()
		Canvas.width, Canvas.height = 1200, 800
		Canvas.units = None
		Canvas.background_color = None

		exec(body.replace(save_match.group(0), ''), {})
		background = Canvas.background_color
		svg = _round_svg_floats(Canvas.save('', as_string=True))
		Canvas.flush()

		pathlib.Path(gallery_dst, filename).write_text(svg)

		pieces.append({
			'name': pathlib.Path(filename).stem,
			'title': title.strip(),
			'description': description.strip(),
			'filename': filename,
			'script_name': filename.replace('.svg', '.py'),
			'width': Canvas.width,
			'height': Canvas.height,
			'background': background,
			'svg': svg,
			'code_html': _highlight(body),
			'line_count': len(body.strip().splitlines()),
		})
	return pieces

gallery = build_gallery()
gallery_by_name = {piece['name']: piece for piece in gallery}

try:
	version = metadata.version('LineDream')
except metadata.PackageNotFoundError:
	version = ''

site_context = {
	'url_root': root,
	'version': version.lstrip('v'),
	'year': datetime.date.today().year,
}

pages = [
	('', 'index.html'), # landing page
	('documentation', 'documentation.html'),
	('about', 'about.html'),
]

for path, template in pages:

	template_obj = env.get_template(template)

	f_name = 'index.html'
	if path:
		f_name = f'{path}/{f_name}'
		os.makedirs(f'{BUILD_FOLDER}/{path}', exist_ok=True)

	with open(f'{BUILD_FOLDER}/{f_name}', 'w') as f:
		f.write(template_obj.render({
			**site_context,
			'doc_nav': str(nav),
			'doc_main': str(docs),
			'hero': gallery_by_name['flow_field'],
			'showcase': gallery_by_name['rectangles'],
			'gallery': [piece for piece in gallery if piece['name'] not in ('flow_field', 'rectangles')],
		}))

# /tutorials used to be a duplicate of the guide; keep the URL alive as a redirect
os.makedirs(f'{BUILD_FOLDER}/tutorials', exist_ok=True)
with open(f'{BUILD_FOLDER}/tutorials/index.html', 'w') as f:
	f.write(f'<!doctype html><meta charset="utf-8"><meta http-equiv="refresh" content="0; url={root}getting-started/">'
			f'<link rel="canonical" href="{root}getting-started/"><a href="{root}getting-started/">Getting Started</a>')

# move css into the folder

folders_to_copy = [
	(f'{SOURCE_FOLDER}/css/', f'{BUILD_FOLDER}/css/'),
	(f'{SOURCE_FOLDER}/static/', f'{BUILD_FOLDER}/static/'),
	# ('website/build/css/', 'website/build/documentation/css/')	# TEMP COPY FOR EASE OF DEVELOPMENT

]

for source_dir, target_dir in folders_to_copy:

	file_names = os.listdir(source_dir)

	os.makedirs(target_dir, exist_ok=True)

	for file_name in file_names:

		original_file = pathlib.Path(source_dir, file_name)

		new_path = pathlib.Path(target_dir, file_name)

		if original_file.is_file():
			shutil.copy2(original_file, new_path)
		else:
			os.makedirs(new_path, exist_ok=True)

def isolated_exec(code_str):
	exec(code_str)


links = []

s = f'{SOURCE_FOLDER}/getting-started'
file_names = os.listdir(s)
	# os.makedirs(target_dir, exist_ok=True)

file_order = [file_name for file_name in file_names]
file_order.sort()

contents_order = []

for file in file_order:

	article_name = pathlib.Path(file).stem

	n = 0
	if '_' in article_name:
		n, article_name = article_name.split('_')

	rst_stuff = pathlib.Path(s, file).read_text()
	o = pdoc.markdown2.markdown(rst_stuff)

	soup = BeautifulSoup(o, parser='html.parser')
	pres = soup.find_all('pre')

	for c in pres:
		code = c.text

		made_output=False

		if str(code).endswith('#show_output\n'):
			code = code.replace('#show_output\n', '')

			lines = code.splitlines()

			print_line = None

			for idx, line in enumerate(lines):
				if 'Canvas.save(' in line:
					print_line = idx
					break

			if print_line:

				old_line = lines[print_line]

				if 'Canvas.save(f' in old_line:
					raise Exception("Please do not use f strings in the documentation examples, as it will confuse the build.")

				old_filename = old_line.replace('Canvas.save(', '').replace("'", '').replace('"', '').replace(')','')


				lines[print_line] = f'Canvas.save("{BUILD_FOLDER}/static/{old_filename}")'
				_code = '\n'.join(lines)
				isolated_exec(_code)
				made_output = True

		h = _highlight(code)
		_c = BeautifulSoup(h)
		c.replaceWith(_c)  # Put it where the A element is

		if made_output:
			new_tag = soup.new_tag("img")
			new_tag.append("some text here")
			# this means an image was rendered... Stick it into the parent
			# c.append(new_tag)


		# p.insert(0, c)  # put the A element inside the P (between <p> and </p>)

	# This will attempt to find a title in the three options.
	_titles = soup.find_all('h1')
	_titles.extend(soup.find_all('h2'))
	_titles.extend(soup.find_all('h3'))
	if _titles:
		article_name = _titles[0].text

	article_tag = article_name.replace(' ', '_')

	o = str(soup)

	contents_order.append((f'<li><a href="#{article_tag}">{article_name.title()}</a></li>', f'<div id={article_tag}>{o}</div>'))

article_names = [name for name, _ in contents_order]
articles = [content for _, content in contents_order]

os.makedirs(f'{BUILD_FOLDER}/getting-started', exist_ok=True)
with open(f'{BUILD_FOLDER}/getting-started/index.html', 'w') as f:

	template_obj = env.get_template('getting_started.html')



	f.write(template_obj.render({
		**site_context,
		'tut_articles': articles,
		'tut_contents': article_names
	}))


def build_playground():
	'''Copy the Pyodide playground (browser/) to playground/, with a wheel built from this checkout so it runs the
	same LineDream as the rest of the site rather than the PyPI release.'''
	import subprocess, sys
	src = pathlib.Path(__file__).parent.parent / 'browser'
	dst = pathlib.Path(BUILD_FOLDER, 'playground')
	dst.mkdir(parents=True, exist_ok=True)
	for f in ('index.html', 'packages.mjs', 'worker.mjs'):
		shutil.copy2(src / f, dst / f)
	for old in dst.glob('linedream-*.whl'):
		old.unlink()
	# Cloudflare Pages builds with pip; a uv venv has no pip, so use uv there
	if shutil.which('uv'):
		cmd = ['uv', 'build', '--wheel', '-q', '-o', str(dst), str(src.parent)]
	else:
		cmd = [sys.executable, '-m', 'pip', 'wheel', '--no-deps', '-q', '-w', str(dst), str(src.parent)]
	subprocess.run(cmd, check=True)
	(dst / '.gitignore').unlink(missing_ok=True)  # uv build drops one into the output folder
	wheel = next(dst.glob('linedream-*.whl')).name
	page = dst / 'index.html'
	page.write_text(page.read_text().replace('<html lang="en">', f'<html lang="en" data-wheel="{wheel}">', 1))

build_playground()


def build_terrain():
	'''Copy the terrain app (browser/terrain/) to terrain/. It installs the wheel build_playground() just put in
	playground/, so both pages run the same LineDream.'''
	root = pathlib.Path(__file__).parent.parent / 'browser'
	src, dst = root / 'terrain', pathlib.Path(BUILD_FOLDER, 'terrain')
	if dst.exists():
		shutil.rmtree(dst)
	skip = shutil.ignore_patterns('__pycache__', '*.pyc', 'test')

	def ignore(folder, names):  # of kernels/ (the Rust source of fastpaths' kernels) only the built module ships
		if pathlib.Path(folder).name == 'kernels':
			return [n for n in names if n != 'terrain_kernels.wasm']
		return skip(folder, names)
	shutil.copytree(src, dst, ignore=ignore)
	shutil.copy2(root / 'packages.mjs', dst / 'packages.mjs')
	wheel = next(pathlib.Path(BUILD_FOLDER, 'playground').glob('linedream-*.whl')).name
	page = dst / 'index.html'
	page.write_text(page.read_text().replace('<html lang="en">', f'<html lang="en" data-wheel="../playground/{wheel}">', 1))

build_terrain()

print("run complete.")
print('source dir', SOURCE_FOLDER, pathlib.Path(SOURCE_FOLDER).absolute())
print('dst dir', BUILD_FOLDER, pathlib.Path(BUILD_FOLDER).absolute())
