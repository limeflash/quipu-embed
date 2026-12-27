// Prints the version when every file that names it says the same, else fails.
import { readFile } from 'node:fs/promises';

const places = {
  'Cargo.toml': /^version = "(.+)"$/m,
  'Cargo.lock': /^name = "quipu-embed"\r?\nversion = "(.+)"$/m,
  'js/package.json': /^ {2}"version": "(.+)",$/m,
  'go/version.go': /^const Version = "(.+)"$/m,
  'CHANGELOG.md': /^## (.+)$/m,
};

const found = await Promise.all(Object.entries(places).map(async ([path, pattern]) => {
  const text = await readFile(new URL(`../${path}`, import.meta.url), 'utf8');
  return { path, version: pattern.exec(text)?.[1] };
}));
const [{ version }] = found;
if (!/^\d+\.\d+\.\d+$/.test(version ?? '') || found.some(place => place.version !== version)) {
  console.error('The version must be the same X.Y.Z everywhere:');
  for (const place of found) {
    console.error(`  ${place.path}: ${place.version ?? 'none'}`);
  }
  process.exit(1);
}
console.log(version);
