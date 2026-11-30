#!/usr/bin/env python3
"""Minisign-compatible key generation, signing and checking (Ed25519, pre-hashed BLAKE2b-512).

For publishing the Windows update (scripts/sign-windows-update.sh) where the `minisign` tool is not
installed; its files and the tool's are interchangeable. Needs Python 3 with `cryptography`.

  scripts/minisign.py generate -p packaging/windows/update-signing.pub -s ~/.minisign/termigator-update.key
  scripts/minisign.py sign -s KEY -m FILE         # writes FILE.minisig
  scripts/minisign.py verify -p PUB -m FILE       # checks FILE.minisig

The secret key is written unencrypted (like `minisign -G -W`), readable by its owner only. To put a
password on it, use the real tool: `minisign -C -s KEY`; this script then refuses it and
sign-windows-update.sh uses `minisign`.
"""

import argparse
import base64
import hashlib
import os
import sys
import time

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey

SIG_ALG = b"Ed"  # in keys; signatures use "ED" (pre-hashed)
SIG_ALG_HASHED = b"ED"
CHK_ALG = b"B2"


def die(msg):
    sys.exit(f"minisign.py: {msg}")


def b64_line(path, index):
    lines = [l for l in open(path, encoding="ascii").read().splitlines() if l.strip()]
    if len(lines) <= index:
        die(f"{path}: not a minisign file")
    return base64.b64decode(lines[index])


def generate(pub_path, sec_path):
    if os.path.exists(sec_path):
        die(f"{sec_path} exists; not overwriting a key")
    sk = Ed25519PrivateKey.generate()
    seed = sk.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw,
                            serialization.NoEncryption())
    pk = sk.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    key_id = os.urandom(8)
    secret = seed + pk
    chk = hashlib.blake2b(SIG_ALG + key_id + secret, digest_size=32).digest()
    # kdf_alg 0x0000: not encrypted; salt and limits unused.
    blob = SIG_ALG + b"\0\0" + CHK_ALG + bytes(32) + bytes(8) + bytes(8) + key_id + secret + chk
    os.makedirs(os.path.dirname(os.path.abspath(sec_path)), mode=0o700, exist_ok=True)
    fd = os.open(sec_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="ascii") as f:
        f.write("untrusted comment: minisign encrypted secret key\n")
        f.write(base64.b64encode(blob).decode() + "\n")
    hex_id = key_id[::-1].hex().upper()
    with open(pub_path, "w", encoding="ascii") as f:
        f.write(f"untrusted comment: minisign public key {hex_id}\n")
        f.write(base64.b64encode(SIG_ALG + key_id + pk).decode() + "\n")
    print(f"public key {hex_id} -> {pub_path}\nsecret key -> {sec_path} (keep it safe, back it up)")


def load_secret(path):
    blob = b64_line(path, 1)
    if len(blob) != 158 or blob[:2] != SIG_ALG or blob[4:6] != CHK_ALG:
        die(f"{path}: not a minisign secret key")
    if blob[2:4] != b"\0\0":
        die(f"{path} is password-protected: sign with the minisign tool")
    key_id, secret, chk = blob[54:62], blob[62:126], blob[126:158]
    if hashlib.blake2b(SIG_ALG + key_id + secret, digest_size=32).digest() != chk:
        die(f"{path}: damaged key (checksum)")
    return key_id, Ed25519PrivateKey.from_private_bytes(secret[:32])


def file_hash(path):
    h = hashlib.blake2b(digest_size=64)
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.digest()


def sign(sec_path, path, trusted):
    key_id, sk = load_secret(sec_path)
    sig = sk.sign(file_hash(path))
    if trusted is None:
        trusted = f"timestamp:{int(time.time())}\tfile:{os.path.basename(path)}\thashed"
    global_sig = sk.sign(sig + trusted.encode())
    with open(path + ".minisig", "w", encoding="utf-8") as f:
        f.write("untrusted comment: signature from minisign secret key\n")
        f.write(base64.b64encode(SIG_ALG_HASHED + key_id + sig).decode() + "\n")
        f.write(f"trusted comment: {trusted}\n")
        f.write(base64.b64encode(global_sig).decode() + "\n")
    print(f"{path}.minisig")


def verify(pub_path, path):
    pub = b64_line(pub_path, 1)
    lines = open(path + ".minisig", encoding="utf-8").read().splitlines()
    if len(pub) != 42 or len(lines) < 4 or not lines[2].startswith("trusted comment: "):
        die("not a minisign key / signature")
    sig_blob, global_sig = base64.b64decode(lines[1]), base64.b64decode(lines[3])
    if sig_blob[:2] != SIG_ALG_HASHED or sig_blob[2:10] != pub[2:10]:
        die("signature not pre-hashed or made by another key")
    pk = Ed25519PublicKey.from_public_bytes(pub[10:])
    trusted = lines[2][len("trusted comment: "):]
    try:
        pk.verify(sig_blob[10:], file_hash(path))
        pk.verify(global_sig, sig_blob[10:] + trusted.encode())
    except InvalidSignature:
        die(f"{path}: SIGNATURE DOES NOT MATCH")
    print(f"{path}: signature OK\ntrusted comment: {trusted}")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    g = sub.add_parser("generate")
    g.add_argument("-p", required=True)
    g.add_argument("-s", required=True)
    s = sub.add_parser("sign")
    s.add_argument("-s", required=True)
    s.add_argument("-m", required=True)
    s.add_argument("-t", help="trusted comment (default: timestamp, file name, 'hashed')")
    v = sub.add_parser("verify")
    v.add_argument("-p", required=True)
    v.add_argument("-m", required=True)
    a = p.parse_args()
    if a.cmd == "generate":
        generate(a.p, os.path.expanduser(a.s))
    elif a.cmd == "sign":
        sign(os.path.expanduser(a.s), a.m, a.t)
    else:
        verify(a.p, a.m)


if __name__ == "__main__":
    main()
