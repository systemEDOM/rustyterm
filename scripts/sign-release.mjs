#!/usr/bin/env node
// Signs the combined SHA256SUMS.txt of a RustyTerm release with the offline
// Ed25519 release key (Node crypto only, no dependencies).
//
// Usage:
//   UPDATE_SIGNING_KEY=<base64url seed, no padding> \
//     node scripts/sign-release.mjs <SHA256SUMS.txt> [<SHA256SUMS.txt.sig>]
//
// UPDATE_SIGNING_KEY is the unpadded base64url encoding of the 32-byte Ed25519
// release seed (43 characters, e.g. "ZWLf..." style base64url alphabet
// A-Z a-z 0-9 - _). The script builds a JWK private key:
//
//   { kty: 'OKP', crv: 'Ed25519', d: <UPDATE_SIGNING_KEY>, x: <release pubkey> }
//
// where x is the base64url public key embedded in the updater
// (`ZWLfhOmSGq_uHrHUoTYv_gq3lGK3MpjEJLwMDvVM0Cg`, the JWK form of
// RELEASE_SIGNING_PUBKEY_HEX in crates/rustyterm-updater/src/verify.rs).
// It then signs the exact bytes of <SHA256SUMS.txt> with
// `crypto.sign(null, bytes, key)` and writes the 64 raw signature bytes (not
// hex, no envelope, no trailing newline) to <SHA256SUMS.txt.sig> by default.
//
// The script fails clearly when UPDATE_SIGNING_KEY is missing or malformed,
// when the seed does not derive the embedded release public key, or when the
// input is missing/empty. It never logs key material.
//
// Environment:
//   UPDATE_SIGNING_KEY         unpadded base64url 32-byte Ed25519 release seed (required)
//   UPDATE_SIGNING_PUBKEY_HEX  optional expected public key (64 lowercase hex);
//                              tests only - the workflow never sets it. When
//                              unset, the expected key is read from
//                              RELEASE_SIGNING_PUBKEY_HEX in
//                              crates/rustyterm-updater/src/verify.rs.
//
// Exit codes: 0 success, 1 failure, 2 usage error.

import { createPrivateKey, createPublicKey, sign, verify } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(SCRIPT_DIR, '..');
const UPDATER_VERIFY_RS = resolve(REPO_ROOT, 'crates/rustyterm-updater/src/verify.rs');
// JWK `x` of the release public key: base64url of RELEASE_SIGNING_PUBKEY_HEX
// (6562df84e9921aafee1eb1d4a1362ffe0ab79462b73298c424bc0c0ef54cd028).
const RELEASE_SIGNING_PUBKEY_X = 'ZWLfhOmSGq_uHrHUoTYv_gq3lGK3MpjEJLwMDvVM0Cg';

function fail(message) {
  console.error(`sign-release: ${message}`);
  process.exit(1);
}

function usage() {
  console.log(`Usage: UPDATE_SIGNING_KEY=<unpadded base64url 32-byte Ed25519 seed> \\
  node scripts/sign-release.mjs <SHA256SUMS.txt> [<SHA256SUMS.txt.sig>]

Writes the 64 raw Ed25519 signature bytes over the exact input file bytes.
The signature path defaults to <input>.sig. The seed must derive the release
public key embedded in crates/rustyterm-updater/src/verify.rs.`);
}

// Strict unpadded base64url of exactly 32 bytes (43 characters).
function parseSeedBase64url(raw) {
  const text = (raw ?? '').trim();
  if (!text) fail('UPDATE_SIGNING_KEY is not set');
  if (text.includes('=')) {
    fail('UPDATE_SIGNING_KEY must be unpadded base64url (remove "=" padding)');
  }
  if (!/^[A-Za-z0-9_-]{43}$/.test(text)) {
    fail('UPDATE_SIGNING_KEY must be a 43-character unpadded base64url string (32-byte Ed25519 seed)');
  }
  const seed = Buffer.from(text, 'base64url');
  if (seed.length !== 32) {
    fail('UPDATE_SIGNING_KEY did not decode to 32 bytes');
  }
  if (seed.toString('base64url') !== text) {
    fail('UPDATE_SIGNING_KEY is not canonical unpadded base64url (unused trailing bits must be zero)');
  }
  return text;
}

// Expected release public key, as 64-hex and as the JWK `x` (base64url).
function expectedReleaseKey() {
  const override = (process.env.UPDATE_SIGNING_PUBKEY_HEX ?? '').trim().toLowerCase();
  if (override) {
    if (!/^[0-9a-f]{64}$/.test(override)) {
      fail('UPDATE_SIGNING_PUBKEY_HEX must be 64 lowercase hex characters');
    }
    return {
      hex: override,
      x: Buffer.from(override, 'hex').toString('base64url'),
      source: 'UPDATE_SIGNING_PUBKEY_HEX (tests only)',
    };
  }
  if (!existsSync(UPDATER_VERIFY_RS)) {
    fail(
      `embedded key source not found: ${UPDATER_VERIFY_RS}; run from a repository checkout`,
    );
  }
  const source = readFileSync(UPDATER_VERIFY_RS, 'utf8');
  const match = /RELEASE_SIGNING_PUBKEY_HEX\s*:\s*&str\s*=\s*"([0-9a-f]{64})"/.exec(source);
  if (!match) {
    fail(`could not read RELEASE_SIGNING_PUBKEY_HEX from ${UPDATER_VERIFY_RS}`);
  }
  const hex = match[1];
  const x = Buffer.from(hex, 'hex').toString('base64url');
  if (x !== RELEASE_SIGNING_PUBKEY_X) {
    fail(
      `embedded public key ${hex} in verify.rs has JWK x ${x}, but scripts/sign-release.mjs expects ${RELEASE_SIGNING_PUBKEY_X}; update the signing script when rotating the key`,
    );
  }
  return { hex, x, source: 'crates/rustyterm-updater/src/verify.rs' };
}

const args = process.argv.slice(2);
if (args.length === 0) {
  usage();
  process.exit(2);
}
if (args.includes('--help') || args.includes('-h')) {
  usage();
  process.exit(0);
}
if (args.length > 2) {
  usage();
  fail('too many arguments');
}

const indexPath = resolve(process.cwd(), args[0]);
const sigPath = resolve(process.cwd(), args[1] ?? `${args[0]}.sig`);
if (!existsSync(indexPath)) fail(`checksums file not found: ${indexPath}`);
const message = readFileSync(indexPath);
if (message.length === 0) fail(`checksums file is empty: ${indexPath}`);

const expected = expectedReleaseKey();
const seed = parseSeedBase64url(process.env.UPDATE_SIGNING_KEY);

// Import the private key from an OKP/Ed25519 JWK. `d` is the unpadded
// base64url seed and `x` is the release public key (base64url).
let privateKey;
try {
  privateKey = createPrivateKey({
    key: { kty: 'OKP', crv: 'Ed25519', d: seed, x: expected.x },
    format: 'jwk',
  });
} catch (error) {
  // Do not echo key material or raw library messages that could include it.
  fail(`UPDATE_SIGNING_KEY could not be imported as an Ed25519 JWK (${error?.code ?? 'invalid key'})`);
}

const publicKey = createPublicKey(privateKey);
const spki = publicKey.export({ format: 'der', type: 'spki' });
const pubkeyHex = spki.subarray(spki.length - 32).toString('hex');
if (pubkeyHex !== expected.hex) {
  fail(
    `UPDATE_SIGNING_KEY derives public key ${pubkeyHex}, which does not match the embedded release key ${expected.hex} (${expected.source})`,
  );
}

// Ed25519 signs the message bytes directly (algorithm = null).
let signature;
try {
  signature = sign(null, message, privateKey);
} catch (error) {
  fail(`signing failed (${error?.code ?? 'unknown error'})`);
}
if (signature.length !== 64) fail(`unexpected Ed25519 signature length: ${signature.length}`);
if (!verify(null, message, publicKey, signature)) fail('signature self-check failed');

writeFileSync(sigPath, signature);
console.log(
  `Signed ${args[0]} (${message.length} bytes) -> ${args[1] ?? `${args[0]}.sig`} (${signature.length} bytes, raw Ed25519)`,
);
console.log(`Release public key: ${pubkeyHex} (JWK x ${expected.x}; matches ${expected.source})`);
