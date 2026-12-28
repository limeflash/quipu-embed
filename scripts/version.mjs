// Prints the version when every file that names it says the same, else fails.
import { readFile } from 'node:fs/promises';

const places = {
  'Cargo.toml': /^version = "(.+)"$/m,
  'js/package.json': /^ {2}"version": "(.+)",$/m,
  'go/version.go': /^const Version = "(.+)"$/m,
  'CHANGELOG.md': /^## (.+)$/m,
};

const read = path => readFile(new URL(`../${path}`, import.meta.url), 'utf8');
const found = await Promise.all(Object.entries(places).map(async ([path, pattern]) => {
  return { path, version: pattern.exec(await read(path))?.[1] };
}));
// Both packages take the number of the workspace, so the .wasm cannot say another one.
const lock = await read('Cargo.lock');
for (const [name, path] of [['quipu-embed', 'Cargo.toml'], ['quipu-embed-wasm', 'wasm/Cargo.toml']]) {
  const inherits = /^\[package\]$[^[]*^version\.workspace = true$/m.test(await read(path));
  const locked = new RegExp(`^name = "${name}"\\r?\\nversion = "(.+)"$`, 'm').exec(lock)?.[1];
  found.push({ path: `${name} in Cargo.lock`, version: locked });
  if (!inherits) {
    found.push({ path: `${path}, which must have version.workspace = true` });
  }
}
const [{ version }] = found;
if (!/^\d+\.\d+\.\d+$/.test(version ?? '') || found.some(place => place.version !== version)) {
  console.error('The version must be the same X.Y.Z everywhere:');
  for (const place of found) {
    console.error(`  ${place.path}: ${place.version ?? 'none'}`);
  }
  process.exit(1);
}
console.log(version);
