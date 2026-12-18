#!/usr/bin/env python3
"""Check CI policy with PyYAML."""

import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

import yaml

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = Path('.github/workflows')
BUILD = WORKFLOWS / 'build-system.yml'
CAMPAIGN = WORKFLOWS / 'campaign.yml'
BOOTSTRAP = Path('.github/actions/verified-nix')
REVIEW = Path('.github/ci/upstream.json')

# Review the complete parsed writer job and the release transfer steps.
WRITERS = {
    (BUILD, 'publish-receipts'): ({'actions': 'read', 'contents': 'write'}, 'b943d29c341f7740dd80915852063093cd1021b1ba796a4ab53bf3faaf9413e9'),
    (CAMPAIGN, 'report-failures'): ({'issues': 'write'}, 'eb9ffe4760cc26ed0c9c0aaecbd37ed24ef5405d393031cf8f8778384d979d27'),
}
TRANSFER = '7fd4424ff1767af5181d95d4787692ead76a58e80561339e2420ddcc71e22e33'
SHA = re.compile(r'[a-f0-9]{40}')
TOKEN = re.compile(r'\bgithub\s*(?:\.\s*token\b|\[\s*[\'\"]token[\'\"]\s*\])|\bsecrets\b', re.I)
TOKEN_ENV = {'GH_TOKEN', 'GITHUB_TOKEN', 'GH_ENTERPRISE_TOKEN', 'GITHUB_ENTERPRISE_TOKEN', 'INPUT_GITHUB_ACCESS_TOKEN'}


class PolicyError(ValueError):
    pass


def require(condition, message):
    if not condition:
        raise PolicyError(message)


class Loader(yaml.SafeLoader):
    # Use YAML 1.2 boolean rules. Do not interpret `on` as true.
    yaml_implicit_resolvers = {
        key: [rule for rule in rules if rule[0] != 'tag:yaml.org,2002:bool']
        for key, rules in yaml.SafeLoader.yaml_implicit_resolvers.items()
    }

    def construct_mapping(self, node, deep=False):
        result = {}
        for key, value in node.value:
            key = self.construct_object(key, deep=deep)
            require(isinstance(key, str) and key not in result, 'duplicate or invalid YAML key')
            result[key] = self.construct_object(value, deep=deep)
        return result


Loader.add_implicit_resolver('tag:yaml.org,2002:bool', re.compile(r'^(?:true|false)$', re.I), list('tTfF'))


def load_yaml(path):
    text = path.read_text(encoding='utf-8')
    require(not any(isinstance(token, yaml.tokens.AliasToken) for token in yaml.scan(text)), 'YAML aliases need policy review')
    return yaml.load(text, Loader=Loader)


def fingerprint(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


def uses_policy(step, reviewed):
    ref = step['uses']
    require(isinstance(ref, str), 'invalid uses reference')
    if ref.startswith('./'):
        require('@' not in ref and '..' not in Path(ref).parts, 'invalid local uses reference')
        return
    repository, sep, commit = ref.rpartition('@')
    require(sep and SHA.fullmatch(commit), f'uses must specify a full commit: {ref}')
    require(repository in reviewed and reviewed[repository]['commit'] == commit, f'uses lacks an approved upstream pin: {ref}')
    if repository == 'actions/checkout':
        options = step.get('with', {})
        require(options.get('persist-credentials') is False and 'token' not in options and 'ssh-key' not in options,
                'checkout must not persist credentials or receive a custom credential')


def check_tree(node, reviewed, token_path=None, path=()):
    if isinstance(node, dict):
        if 'uses' in node:
            uses_policy(node, reviewed)
        for key, value in node.items():
            child = (*path, key)
            if key in TOKEN_ENV or key == 'secrets':
                require(child == token_path and value == '${{ github.token }}', 'credential outside approved step')
            check_tree(value, reviewed, token_path, child)
    elif isinstance(node, list):
        for index, item in enumerate(node):
            check_tree(item, reviewed, token_path, (*path, index))
    elif isinstance(node, str) and path != token_path:
        for expression in re.findall(r'\$\{\{(.*?)\}\}', node, re.S):
            require(not TOKEN.search(expression), 'credential expression outside approved step')


def check_workflow(path, workflow, reviewed):
    require(workflow.get('permissions') == {}, 'workflow must default to no token permissions')
    check_tree({key: value for key, value in workflow.items() if key != 'jobs'}, reviewed)
    for filename, name in WRITERS:
        if filename == path:
            require(name in workflow['jobs'], f'missing writer: {name}')
    for name, job in workflow['jobs'].items():
        writer = WRITERS.get((path, name))
        token_path = None
        if writer:
            permissions, digest = writer
            require(job.get('permissions') == permissions, f'{name}: wrong writer permissions')
            require(fingerprint(job) == digest, f'{name}: writer differs from the reviewed job')
            token_path = ('steps', 0, 'env', 'GH_TOKEN')
        else:
            require(job.get('permissions', {}) in ({}, {'contents': 'read'}), f'{name}: producer token is not read-only')
            if path == BUILD and name == 'matrix':
                steps = job['steps']
                require(fingerprint(steps[-2:]) == TRANSFER, 'build receipt transfer differs from reviewed steps')
                approved = [i for i, step in enumerate(steps) if step.get('name') == 'Download the private Mantle source bundle']
                require(len(approved) == 1, 'missing or duplicate Mantle download step')
                source = steps[approved[0]]
                require(job.get('permissions') == {'contents': 'read'} and 'uses' not in source and
                        source.get('if') == "matrix.adapter == 'mantle'" and 'gh release download ' in source.get('run', ''),
                        'Mantle source download must use read-only credentials')
                token_path = ('steps', approved[0], 'env', 'GH_TOKEN')
        check_tree(job, reviewed, token_path)


def inventory(root):
    workflows = {p.relative_to(root) for p in (root / WORKFLOWS).glob('*.y*ml') if p.suffix in ('.yml', '.yaml')}
    paths = subprocess.check_output(['git', '-C', str(root), 'ls-files', '-z', '--cached', '--others', '--exclude-standard'])
    composites = {Path(p) for p in paths.decode().split('\0') if Path(p).name in ('action.yml', 'action.yaml')}
    return workflows, composites


def check(root):
    review = json.loads((root / REVIEW).read_text())
    reviewed = review['actions']
    require(bool(review['reviewer']), 'missing upstream pin reviewer')
    for name, entry in reviewed.items():
        repo = '/'.join(name.split('/')[:2])
        upstream = f'https://github.com/{repo}/'
        require(SHA.fullmatch(entry['commit']) and entry['label'] and entry['review'] and
                all(entry[key].startswith(upstream) for key in ('release', 'compare')), f'{name}: incomplete provenance')
    workflows, composites = inventory(root)
    require({BUILD, CAMPAIGN} <= workflows and BOOTSTRAP / 'action.yml' in composites, 'missing CI boundary definition')
    for path in sorted(workflows | composites):
        try:
            config = load_yaml(root / path)
            if path in workflows:
                require('releases.nixos.org' not in (root / path).read_text(), 'use the verified Nix bootstrap')
                check_workflow(path, config, reviewed)
            else:
                check_tree(config, reviewed)
        except (PolicyError, TypeError, KeyError, AttributeError, yaml.YAMLError) as error:
            raise PolicyError(f'{path}: {error}') from error
    installer = (root / BOOTSTRAP / 'install.sh').read_text()
    for profile, entry in review['nix']['profiles'].items():
        pattern = rf'^  {re.escape(profile)}\)\n    version=([\d.]+)\n    sha256=([0-9a-f]{{64}})$'
        match = re.search(pattern, installer, re.M)
        require(match and match.groups() == (entry['version'], entry['installer_sha256']), f'{profile}: Nix pin differs from review')
    return len(workflows), len(composites)


def main():
    try:
        workflows, composites = check(ROOT)
    except PolicyError as error:
        print(error, file=sys.stderr)
        return 1
    print(f'CI policy: {workflows} workflows, {composites} action definitions')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
