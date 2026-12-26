# Where this crate comes from

The code of `messenger-signal` was written from the sources below, without
opening a GPL or AGPL Signal implementation while writing it. This file lists
every source consulted. Update it whenever a new source is used.

One of them was not written that way: `docs/e2ee-wire-notes.md` describes
Messenger's wire format, and for some facts in its section 8 whoever wrote it
looked at `go.mau.fi/libsignal` (GPL-3.0) and cites the lines. The notes hold
facts in their own words, no code. So this is a careful separation, not a
strict clean room.

## Not opened while writing the crate (and must not be)

- `libsignal` (AGPL-3.0)
- `go.mau.fi/libsignal` (GPL-3.0)
- `libsignal-protocol-c`, `libsignal-protocol-java` (GPL-3.0)
- the Signal-protocol parts of `mautrix/meta` and `whatsmeow`

## Sources consulted

| Source | Used for |
|---|---|
| Signal, *The XEdDSA and VXEdDSA Signature Schemes* (signal.org/docs/specifications/xeddsa/) | XEdDSA sign/verify, Montgomery-to-Edwards conversion with sign bit 0, 64-byte random nonce prefix, `hash1` domain separation |
| Signal, *The X3DH Key Agreement Protocol* (signal.org/docs/specifications/x3dh/) | Prekey bundle shape, DH1-DH4, `F = 0xFF * 32` prefix, HKDF with zero salt |
| Signal, *The Double Ratchet Algorithm* (signal.org/docs/specifications/doubleratchet/) | Root/chain/message key KDFs, DH ratchet step, skipped message keys |
| RFC 7748 (X25519) | X25519 clamping, test vectors (section 5.2, 6.1) |
| RFC 5869 (HKDF) | HKDF-SHA256, test vectors (appendix A) |
| RFC 2104 and RFC 4231 (HMAC) | HMAC-SHA256, test vector |
| RFC 8032 (Ed25519) | Edwards encoding and the verification equation XEdDSA reuses |
| Protocol Buffers encoding guide (protobuf.dev/programming-guides/encoding/) | Varint and length-delimited field encoding |
| Docs of the `curve25519-dalek`, `sha2`, `hmac`, `hkdf`, `cbc`, `aes`, `zeroize`, `subtle` crates | API usage |
| WhatsApp Security Whitepaper (public), sender-keys section | Concept only: per-group sender chain, signing key, hash-ratchet message keys, distribution over pairwise sessions. The document was not re-opened while writing the code; nothing was copied |
| `docs/e2ee-wire-notes.md` (sections 3.2, 3.4, 4.4, 4.5, 8) | Messenger wire facts: version byte `0x33`, HKDF labels, 8-byte MAC, 33-byte identity keys |

## Recalled interoperability facts (not read from code)

These are wire facts recalled from general knowledge of the protocol, not copied
from source. They are checked against captured traffic later (see the README
section "Interop verification"):

- protobuf field numbers of `SignalMessage` and `PreKeySignalMessage`
- MAC input including the version byte
- the XEdDSA signature on a signed prekey covering the 33-byte serialised key
- sender keys: HKDF label `WhisperGroup` and the 16/32 IV/key split, protobuf field numbers of
  `SenderKeyDistributionMessage` and `SenderKeyMessage`, signature over `version ‖ protobuf`,
  33-byte signing key in the distribution message (seeds `0x01`/`0x02` and the 64-byte signature are from the notes)
