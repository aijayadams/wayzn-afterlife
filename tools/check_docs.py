#!/usr/bin/env python3
"""Check that every link between the docs works: files, images and headings. Web links are not checked."""
import os, re, subprocess, sys

os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))


def slug(heading):
    heading = re.sub(r'\[([^\]]*)\]\([^)]*\)', r'\1', heading)
    heading = re.sub(r'[`*]', '', heading).strip().lower()
    return re.sub(r'[^\w\- ]', '', heading).replace(' ', '-')


def headings(path):
    text = re.sub(r'```.*?```', '', open(path, encoding='utf-8').read(), flags=re.S)
    return {slug(h) for h in re.findall(r'^#{1,6} (.+)$', text, re.M)}


files = subprocess.check_output(['git', 'ls-files', '-co', '--exclude-standard', '*.md'], text=True).splitlines()
files = [f for f in files if os.path.exists(f)]
bad = 0
for f in files:
    text = open(f, encoding='utf-8').read()
    for link in re.findall(r'\]\(([^)\s]+)\)', text) + re.findall(r'(?:src|href)="([^"]+)"', text):
        if re.match(r'https?:|mailto:', link):
            continue
        path, _, anchor = link.partition('#')
        target = os.path.normpath(os.path.join(os.path.dirname(f), path)) if path else f
        if not os.path.exists(target) or (anchor and target.endswith('.md') and anchor not in headings(target)):
            print(f'{f}: broken link {link}')
            bad += 1
print(f'{len(files)} pages, {bad} broken links')
sys.exit(bad > 0)
