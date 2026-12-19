# messenger-signal

Clean-room, MIT-licensed Signal one-to-one session layer (X3DH + Double Ratchet)
for Messenger's end-to-end encrypted chats. Phase 1: no networking, no groups.
See `CLEAN-ROOM.md` for sources.

## Decisions on wire details the research notes marked "unverified"

| Detail | Decision | Basis |
|---|---|---|
| MAC input | `sender identity (33B) ‖ receiver identity (33B) ‖ version byte ‖ protobuf`, HMAC-SHA256 truncated to 8 bytes; the 8 MAC bytes are appended after the protobuf | protocol convention; the spec leaves the framing to the implementation |
| Identity keys in the MAC | 33-byte `0x05`-prefixed form | notes section 8 |
| Signed-prekey signature | XEdDSA over the 33-byte serialised signed prekey (`0x05 ‖ key`) | X3DH `Encode(SPK)`; the Messenger stanza carries the raw 32 bytes, so callers add the `0x05` |
| HKDF labels | `WhisperText` (X3DH, salt = 0^32, `0xFF^32` prefix), `WhisperRatchet` (root, salt = root key), `WhisperMessageKeys` (80 bytes: 32 AES, 32 HMAC, 16 IV) | notes section 8 |
| Version byte | `0x33`; accepted when the high nibble is 3 | notes section 3.2 |
| `SignalMessage` fields | 1 ratchet key, 2 counter, 3 previous counter, 4 ciphertext | recalled, unverified |
| `PreKeySignalMessage` fields | 1 one-time prekey id, 2 base key, 3 identity key, 4 message, 5 registration id, 6 signed prekey id | recalled, unverified |
| Previous counter | number of messages sent in the previous sending chain (spec `PN`); the receiver does not depend on it | Double Ratchet spec |
| Skip bounds | 2000 counters per jump, 2000 stored skipped keys (oldest evicted), 5 receiver chains | task brief |

## Interop verification still needed (against real Messenger traffic)

1. Protobuf field numbers of both messages, and whether counters of 0 must be present.
2. MAC framing: whether the version byte is covered, and the identity order for each direction.
3. HKDF labels and the split of the 80 message-key bytes.
4. The signed-prekey signature input (33-byte vs 32-byte key).
5. First-message flow: our responder keeps the X3DH chain key as a sending chain and
   our initiator as a receiver chain; confirm the peer never relies on a different layout.
6. Registration id sign/width, and `state="false"` (stateless prekey) messages, not implemented.
7. Sender keys for groups (`src/sender_key.rs` is a stub).
