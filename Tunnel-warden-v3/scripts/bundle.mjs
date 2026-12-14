import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

process.chdir(fileURLToPath(new URL('../', import.meta.url)));
const run = (cmd, args, options) => execFileSync(cmd, args, { stdio: 'inherit', ...options });
const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--locked', '--no-deps', '--format-version', '1']));
const { version } = metadata.packages.find(p => p.name === 'tunnelwarden-cpui');
const release = join(metadata.target_directory, 'release');
const crate = 'crates/tunnelwarden-cpui';

run('cargo', ['build', '--locked', '--release', '-p', 'tunnelwarden-cpui']);
run(process.execPath, ['scripts/licenses.mjs']);

// Preserve v1 shortcuts and Run entries while keeping the normal Cargo output intact.
const config = JSON.parse(readFileSync(join(crate, 'tauri.conf.json')));
copyFileSync(join(release, 'tunnelwarden.exe'), join(release, config.mainBinaryName + '.exe'));
run(process.execPath, [
  resolve('node_modules/@tauri-apps/cli/tauri.js'), 'bundle', '--ci', '--no-binary-patching',
  '--config', JSON.stringify({ version }),
], { cwd: crate });

const output = resolve('../release-assets', 'v' + version);
mkdirSync(output, { recursive: true });
const hashes = [];
for (const [type, suffix] of [['nsis', '-setup.exe'], ['msi', '_en-US.msi']]) {
  const name = `TunnelWarden_${version}_x64${suffix}`;
  const dest = join(output, name);
  copyFileSync(join(release, 'bundle', type, name), dest);
  hashes.push(createHash('sha256').update(readFileSync(dest)).digest('hex') + '  ' + name);
}
writeFileSync(join(output, 'SHA256SUMS.txt'), hashes.join('\n') + '\n');
console.log('Windows installers saved to', output);
