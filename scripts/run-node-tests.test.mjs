import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { discoverNodeScriptTests, runNodeScriptTests } from './run-node-tests.mjs';

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(scriptsDir, '..');

test('discovers every standalone scripts/*.test.mjs suite including report-web-assets.test.mjs in deterministic order', () => {
  const discovered = discoverNodeScriptTests(scriptsDir).map(file =>
    path.relative(scriptsDir, file).split(path.sep).join('/'),
  );
  const expected = [
    'benchmark-document-analysis.test.mjs',
    'benchmark-installed-reader.test.mjs',
    'measure-command.test.mjs',
    'release-guards.test.mjs',
    'report-web-assets.test.mjs',
    'run-node-tests.test.mjs',
  ];
  for (const suite of expected) {
    assert.ok(discovered.includes(suite), `Expected ${suite} to be discovered, got ${discovered.join(', ')}`);
  }
  assert.deepEqual(discovered, [...discovered].sort());
});

test('walks nested directories, skips node_modules and hidden directories, and fails closed when empty', async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), 'supermd-node-test-discovery-'));
  try {
    assert.throws(() => discoverNodeScriptTests(root), /No standalone Node \*\.test\.mjs suites found/);

    await mkdir(path.join(root, 'nested'), { recursive: true });
    await mkdir(path.join(root, 'node_modules', 'pkg'), { recursive: true });
    await mkdir(path.join(root, '.hidden'), { recursive: true });
    await writeFile(path.join(root, 'helper.mjs'), 'export const x = 1;\n');
    await writeFile(path.join(root, 'zeta.test.mjs'), '');
    await writeFile(path.join(root, 'nested', 'alpha.test.mjs'), '');
    await writeFile(path.join(root, 'node_modules', 'pkg', 'ignored.test.mjs'), '');
    await writeFile(path.join(root, '.hidden', 'secret.test.mjs'), '');

    const relative = discoverNodeScriptTests(root).map(file =>
      path.relative(root, file).split(path.sep).join('/'),
    );
    assert.deepEqual(relative, ['nested/alpha.test.mjs', 'zeta.test.mjs']);

    const calls = [];
    const outcome = runNodeScriptTests({
      rootDir: root,
      execPath: '/custom/node',
      spawn: (command, args, options) => {
        calls.push({ command, args, options });
        return { status: 0, signal: null };
      },
    });
    assert.equal(outcome.exitCode, 0);
    assert.equal(calls.length, 1);
    assert.equal(calls[0].command, '/custom/node');
    assert.equal(calls[0].args[0], '--test');
    assert.equal(calls[0].args.length, 3);
    assert.equal(Boolean(calls[0].options.shell), false);

    const failed = runNodeScriptTests({
      rootDir: root,
      spawn: () => ({ status: null, signal: 'SIGTERM' }),
    });
    assert.equal(failed.exitCode, 1);
    assert.equal(failed.signal, 'SIGTERM');
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test('package.json keeps the standalone Node suites runnable', async () => {
  const pkg = JSON.parse(await readFile(path.join(repoRoot, 'package.json'), 'utf8'));
  assert.equal(pkg.scripts['test:scripts'], 'node scripts/run-node-tests.mjs');
});
