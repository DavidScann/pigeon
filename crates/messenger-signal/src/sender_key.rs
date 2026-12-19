//! Sender keys (group messaging): out of scope for phase 1.
//!
//! TODO(phase 2): `SenderKeyDistributionMessage`, `SenderKeyMessage` and the
//! per-(group, sender) chain state. Notes section 3.4 lists what is known:
//! message key seed byte `0x01`, chain advance seed byte `0x02`, and a 64-byte
//! XEdDSA signature on every `SenderKeyMessage`. The HKDF label for the derived
//! 48 bytes is still unverified and must come from captured traffic or a
//! public specification, not from GPL/AGPL sources.
