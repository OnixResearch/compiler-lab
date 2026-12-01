"""HTML fragments for the offline campaign renderer."""

from html import escape


def text(value):
    return escape(str(value))


def pre(value):
    return f'<pre>{text(value)}</pre>'


def table(headers, rows):
    heading = ''.join(f'<th scope="col">{text(value)}</th>' for value in headers)
    body = ''.join('<tr>' + ''.join(f'<td>{cell}</td>' for cell in row) + '</tr>'
                   for row in rows)
    return f'<table><thead><tr>{heading}</tr></thead><tbody>{body}</tbody></table>'


def page(title, body):
    title = text(title)
    return f'''<!doctype html>
<html lang="en"><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
body {{ font: 1rem system-ui, sans-serif; margin: 2rem; }}
table {{ border-collapse: collapse; }}
td, th {{ border: 1px solid gray; padding: .45rem; text-align: left; }}
pre {{ white-space: pre-wrap; overflow-wrap: anywhere; }}
.panels {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 19rem), 1fr)); gap: 1rem; }}
article {{ border-top: 1px solid gray; }}
</style><body><main><h1>{title}</h1>{body}</main></body></html>
'''
