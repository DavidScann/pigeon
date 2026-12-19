# messenger-signal

Clean-room, MIT-licensed Signal one-to-one session layer (X3DH + Double Ratchet)
for Messenger's end-to-end encrypted chats. No networking. Group messaging uses sender keys (`sender_key`, `sender_wire`, `group`).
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
| Sender chain | message key seed `HMAC(chain_key, 0x01)`, chain advance `HMAC(chain_key, 0x02)` | notes sections 3.4 and 8 |
| Sender message key | `HKDF-SHA256(salt = none, ikm = seed, info = "WhisperGroup")`, 48 bytes: IV = first 16, AES-256 key = last 32; AES-256-CBC with PKCS#7 | label and split recalled, unverified |
| `SenderKeyDistributionMessage` | `0x33 ‖ protobuf{1: chain id, 2: iteration, 3: chain key (32B), 4: signing key (33B)}` | field numbers recalled, unverified |
| `SenderKeyMessage` | `0x33 ‖ protobuf{1: chain id, 2: iteration, 3: ciphertext} ‖ 64-byte XEdDSA signature` over `version ‖ protobuf` | signature length from notes section 8; field numbers and signed range recalled, unverified |
| Sender-key bounds | jump of at most 2000 iterations, 2000 skipped keys per chain (oldest evicted), 5 chains per `(group, sender)` | mirrors the 1:1 bounds |
| Sender-key policy | signature is checked before the chain moves; a later padding failure commits nothing; a repeated distribution message never rolls a chain back; a new distribution reports the chain's *current* iteration | design decision (forward secrecy for late joiners) |

## Interop verification still needed (against real Messenger traffic)

1. Protobuf field numbers of both messages, and whether counters of 0 must be present.
2. MAC framing: whether the version byte is covered, and the identity order for each direction.
3. HKDF labels and the split of the 80 message-key bytes.
4. The signed-prekey signature input (33-byte vs 32-byte key).
5. First-message flow: our responder keeps the X3DH chain key as a sending chain and
   our initiator as a receiver chain; confirm the peer never relies on a different layout.
6. Registration id sign/width, and `state="false"` (stateless prekey) messages, not implemented.
7. Sender keys, all recalled and to be checked against captures:
   - the HKDF label `"WhisperGroup"` and the IV (16) / key (32) split of the 48 bytes;
   - protobuf field numbers of `SenderKeyDistributionMessage` (1 id, 2 iteration, 3 chain key, 4 signing key)
     and `SenderKeyMessage` (1 id, 2 iteration, 3 ciphertext), and whether zero values must be present;
   - the signed range (`version ‖ protobuf`) and the 33-byte (`0x05`-prefixed) signing key in the distribution message;
   - whether the chain key in a distribution message is the key *at* the stated iteration (assumed), and
     the sender-state limit of 5.
   Seeds `0x01`/`0x02` and the 64-byte signature come from the research notes, section 8.
