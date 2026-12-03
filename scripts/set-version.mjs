#!/usr/bin/env node
// Writes the release version into the Cargo workspace and the lock file.
//   node scripts/set-version.mjs 0.0.1-alpha.1
import { readFileSync, writeFileSync } from 'node:fs'

const [version] = process.argv.slice(2)
if (!/^\d+\.\d+\.\d+(-(alpha|beta)\.\d+)?$/.test(version ?? '')) throw new Error(`Invalid version '${version}'.`)

// Fails loudly when a manifest no longer has the line, rather than releasing a stale version.
const replace = (path, pattern) => {
  const text = readFileSync(path, 'utf8')
  if (!pattern.test(text)) throw new Error(`${path}: nothing matches ${pattern}`)
  writeFileSync(path, text.replace(pattern, `$1${version}`))
}

replace('Cargo.toml', /(\[workspace\.package\]\nversion = ")[^"]*/)
for (const crate of ['static-space', 'static-space-core', 'static-space-platform', 'static-spaced']) {
  replace('Cargo.lock', new RegExp(`(name = "${crate}"\\nversion = ")[^"]*`))
}
console.log(`version ${version}`)
