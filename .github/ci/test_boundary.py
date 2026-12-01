#!/usr/bin/env python3
"""Exercise CI policy and publication with no network or real credentials."""

from copy import deepcopy
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import check_policy as policy


ROOT = policy.ROOT
COMMIT = '0' * 40
CANARY = 'synthetic-private-source-and-token-canary'
RUN_ENV = {
    'PATH': os.environ['PATH'], 'GITHUB_REPOSITORY': 'brittonr/compiler-lab',
    'GITHUB_REF': 'refs/heads/main', 'GITHUB_REF_PROTECTED': 'true',
    'GITHUB_EVENT_NAME': 'workflow_dispatch', 'GITHUB_RUN_ID': '1234',
    'GITHUB_RUN_ATTEMPT': '2', 'GITHUB_SHA': COMMIT, 'APPROVED_RELEASE_TAG': 'evidence-test',
}


def workflow(path):
    return policy.load_yaml(ROOT / path)


def release_step():
    return workflow(policy.BUILD)['jobs']['publish-receipts']['steps'][0]['run']


def receipt_step():
    return workflow(policy.BUILD)['jobs']['matrix']['steps'][-2]['run']


def make_zip(record, extra=None, filename='receipt.json'):
    buffer = BytesIO()
    with ZipFile(buffer, 'w') as archive:
        archive.writestr(filename, (json.dumps(record, sort_keys=True, separators=(',', ':')) + '\n').encode())
        if extra:
            archive.writestr(extra, CANARY)
    return buffer.getvalue()


class StaticTests(unittest.TestCase):
    def setUp(self):
        self.reviewed = json.loads((ROOT / policy.REVIEW).read_text())['actions']

    def test_inventory(self):
        workflows, composites = policy.check(ROOT)
        self.assertGreaterEqual(workflows, 7)
        self.assertGreaterEqual(composites, 2)

    def test_action_mutations(self):
        checkout = self.reviewed['actions/checkout']['commit']
        options = {'with': {'persist-credentials': False}}
        policy.uses_policy({'uses': f'actions/checkout@{checkout}', **options}, self.reviewed)
        for ref in ('v4', checkout[:12], 'a' * 40):
            for config in ({'steps': [{'uses': f'actions/checkout@{ref}', **options}]},
                           {'jobs': {'call': {'uses': f'owner/repo/.github/workflows/example.yml@{ref}'}}}):
                with self.subTest(ref=ref, config=config), self.assertRaises(policy.PolicyError):
                    policy.check_tree(config, self.reviewed)
        with self.assertRaisesRegex(policy.PolicyError, 'persist'):
            policy.uses_policy({'uses': f'actions/checkout@{checkout}'}, self.reviewed)

    def test_credential_scope_mutations(self):
        for path, name in [(policy.BUILD, 'publish-receipts'), (policy.CAMPAIGN, 'report-failures')]:
            config = workflow(path)
            policy.check_workflow(path, config, self.reviewed)
            for step in ({'run': 'cargo build'}, {'uses': 'actions/checkout@' + self.reviewed['actions/checkout']['commit']},
                         {'uses': './.github/actions/verified-nix'}):
                variant = deepcopy(config)
                variant['jobs'][name]['steps'].insert(0, step)
                with self.subTest(writer=name, step=step), self.assertRaisesRegex(policy.PolicyError, 'reviewed job'):
                    policy.check_workflow(path, variant, self.reviewed)
        for field in ('workflow permission', 'build permission', 'job token', 'step token', 'extra artifact'):
            config = workflow(policy.BUILD)
            job = config['jobs']['matrix']
            if field == 'workflow permission':
                config['permissions'] = 'write-all'
            elif field == 'build permission':
                job['permissions']['contents'] = 'write'
            elif field == 'job token':
                job['env'] = {'GH_TOKEN': '${{ github.token }}'}
            elif field == 'step token':
                job['steps'][0]['env'] = {'CUSTOM': "${{ github['token'] }}"}
            else:
                job['steps'][-1]['with']['path'] += '\n.npmrc'
            with self.subTest(field=field), self.assertRaises(policy.PolicyError):
                policy.check_workflow(policy.BUILD, config, self.reviewed)


class BootstrapTests(unittest.TestCase):
    def test_installer_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            installer = Path(directory) / 'install'
            sentinel = Path(directory) / 'sentinel'
            safe = b'printf ok > "$1"\n'
            expected = sha256(safe).hexdigest()
            command = ['bash', str(ROOT / policy.BOOTSTRAP / 'verify-and-run.sh'), str(installer)]
            for content, digest, accepted in [(safe, expected, True),
                                              (safe.replace(b'ok', b'ox'), expected, False),
                                              (safe, '', False)]:
                with self.subTest(digest=digest, accepted=accepted):
                    sentinel.unlink(missing_ok=True)
                    installer.write_bytes(content)
                    result = subprocess.run([*command, digest, str(sentinel)], capture_output=True)
                    self.assertEqual(result.returncode == 0, accepted)
                    self.assertEqual(sentinel.exists(), accepted)
                    if accepted:
                        self.assertEqual(sentinel.read_bytes(), b'ok')


class PublicationTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.temp = Path(self.directory.name)
        self.env = {**RUN_ENV, 'RUNNER_TEMP': str(self.temp)}
        self.commit = COMMIT
        self.record = dict(schema=1, repository=RUN_ENV['GITHUB_REPOSITORY'], commit=self.commit,
                           run_id='1234', run_attempt='2', adapter='crane', platform='Linux', result='failure')
        self.repo = {'id': 44, 'full_name': self.record['repository'], 'private': True, 'visibility': 'private'}
        self.release = {'tag_name': self.env['APPROVED_RELEASE_TAG']}
        self.calls = []
        namespace = {'__name__': 'synthetic'}
        code = release_step().split("<<'PY'\n", 1)[1].removesuffix('PY\n')
        exec(compile(code, 'publish-receipts', 'exec'), namespace)
        self.publisher = namespace

    def publish(self, archive, metadata=None, env=None):
        entry = {'name': 'build-receipt-1234-2-crane-Linux', 'id': 99, 'expired': False,
                 'workflow_run': {'id': 1234, 'head_sha': self.commit, 'repository_id': 44, 'head_repository_id': 44},
                 'size_in_bytes': len(archive), 'digest': 'sha256:' + sha256(archive).hexdigest()}
        entry.update(metadata or {})

        def api(endpoint, *args):
            if endpoint == '':
                return self.repo
            if endpoint == 'releases/tags/evidence-test':
                return self.release
            self.assertEqual((endpoint, args), ('actions/runs/1234/artifacts?per_page=100', ('--paginate', '--slurp')))
            return [{'artifacts': [entry]}]

        def upload(command, check):
            self.assertTrue(check)
            self.assertEqual(command[:4], ['gh', 'release', 'upload', 'evidence-test'])
            self.assertEqual(command[5:], ['--repo', self.repo['full_name']])
            asset = Path(command[4])
            self.assertEqual(asset.name, 'build-system-1234-2.json')
            self.calls.append(asset.read_bytes())

        def download(artifact_id):
            self.assertEqual(artifact_id, 99)
            return archive

        self.publisher.update(api=api, download=download, subprocess=SimpleNamespace(run=upload))
        with patch.dict(os.environ, {**self.env, **(env or {})}, clear=True):
            self.publisher['main']()

    def test_receipt_producer_excludes_workspace_and_environment(self):
        output = self.temp / 'step-output'
        (self.temp / 'mantle-sources.tar.gz').write_text(CANARY)
        (self.temp / 'raw.log').write_text(CANARY)
        env = {**self.env, 'GITHUB_OUTPUT': str(output), 'ADAPTER': 'crane', 'PLATFORM': 'Linux',
               'RESULT': 'failure', 'GH_TOKEN': CANARY}
        subprocess.run(['bash', '-e', '-c', receipt_step()], env=env, cwd=self.temp, check=True)
        path = Path(output.read_text().strip().removeprefix('path='))
        self.assertEqual(list(path.parent.iterdir()), [path])
        self.assertNotIn(CANARY, path.read_text())
        self.assertEqual(json.loads(path.read_bytes()), self.record)
        output.unlink()
        invalid = subprocess.run(['bash', '-e', '-c', receipt_step()], env={**env, 'RESULT': CANARY},
                                 cwd=self.temp, capture_output=True)
        self.assertNotEqual(invalid.returncode, 0)
        self.assertFalse(output.exists())
        self.assertNotIn(CANARY.encode(), invalid.stderr)

    def test_valid_receipt(self):
        self.publish(make_zip(self.record))
        self.assertEqual([json.loads(asset) for asset in self.calls], [{'schema': 1, 'receipts': [self.record]}])

    def test_wrong_run_attempt_commit_or_destination(self):
        for name, value in [('run_id', '1235'), ('run_attempt', '1'), ('commit', '1' * 40),
                            ('repository', 'another/compiler-lab'), ('adapter', 'buck2')]:
            with self.subTest(name=name), self.assertRaisesRegex(SystemExit, 'current run'):
                self.publish(make_zip({**self.record, name: value}))
        with self.assertRaisesRegex(SystemExit, 'origin'):
            self.publish(make_zip(self.record), {'workflow_run': {'id': 9999}})
        with self.assertRaisesRegex(SystemExit, 'context'):
            self.publish(make_zip(self.record), env={'GITHUB_EVENT_NAME': 'pull_request_target'})
        with self.assertRaisesRegex(SystemExit, 'tag'):
            self.publish(make_zip(self.record), env={'APPROVED_RELEASE_TAG': '--repo'})
        self.release['tag_name'] = 'wrong-tag'
        with self.assertRaisesRegex(SystemExit, 'approved release'):
            self.publish(make_zip(self.record))
        self.repo['private'] = False
        with self.assertRaisesRegex(SystemExit, 'private repository'):
            self.publish(make_zip(self.record))
        self.assertEqual(self.calls, [])

    def test_source_token_and_digest_canaries(self):
        for archive, metadata in [(make_zip({**self.record, 'secret': CANARY}), None),
                                  (make_zip(self.record, extra='mantle-sources.tar.gz'), None),
                                  (make_zip(self.record, filename='../.git/config'), None),
                                  (make_zip({**self.record, 'result': CANARY}), None),
                                  (make_zip(self.record), {'digest': 'sha256:' + 'a' * 64}),
                                  (make_zip(self.record), {'size_in_bytes': 8193})]:
            with self.assertRaises(SystemExit) as error:
                self.publish(archive, metadata)
            self.assertNotIn(CANARY, str(error.exception))
        self.assertEqual(self.calls, [])

    def test_issues_use_only_fixed_run_bound_values(self):
        script = workflow(policy.CAMPAIGN)['jobs']['report-failures']['steps'][0]['run']
        gh = self.temp / 'gh'
        calls = self.temp / 'calls'
        gh.write_text('#!/bin/bash\nset -eu\n[[ "$GH_TOKEN" == "fake-writer-token" ]]\nprintf "%s\\n" "$@" >> "$CALLS"\n')
        gh.chmod(0o700)
        (self.temp / 'summary.md').write_text(CANARY)
        env = {**self.env, 'PATH': f'{self.temp}:{self.env["PATH"]}', 'CALLS': str(calls),
               'GH_TOKEN': 'fake-writer-token', 'CAMPAIGN_RESULT': 'failure', 'SWEEP_RESULT': 'success'}
        command = ['bash', '-e', '-c', script]
        subprocess.run(command, env=env, cwd=self.temp, check=True)
        posted = calls.read_text()
        self.assertIn('https://github.com/brittonr/compiler-lab/actions/runs/1234/attempts/2', posted)
        self.assertIn('create', posted)
        self.assertNotIn(CANARY, posted)
        self.assertNotIn(env['GH_TOKEN'], posted)
        for changes in [{'SWEEP_RESULT': CANARY}, {'GITHUB_EVENT_NAME': 'pull_request_target'},
                        {'GITHUB_RUN_ATTEMPT': '../2'}, {'GITHUB_REPOSITORY': 'fork/compiler-lab'}]:
            with self.subTest(changes=changes):
                calls.unlink(missing_ok=True)
                result = subprocess.run(command, env={**env, **changes}, cwd=self.temp, capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse(calls.exists())
                self.assertNotIn(CANARY.encode(), result.stderr)


if __name__ == '__main__':
    unittest.main()
