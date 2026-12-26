# Messenger E2EE (Labyrinth-over-WhatsApp-stack) — implementation notes for a Rust client

Status: notes from before the client was written; [e2ee-client.md](e2ee-client.md) says what was tried since. Anything not read in source is marked **unverified**.

## 0. Sources and conventions

| Short | What | Licence |
|---|---|---|
| `MM:` | mautrix/meta v0.2611.0, `pkg/…` | AGPL-3.0 |
| `WM:` | whatsmeow, shallow clone of `tulir/whatsmeow` HEAD `6986d87` (2026-12-16) | MPL-2.0 |
| `LS:` | `tulir/libsignal-protocol-go` (imported as `go.mau.fi/libsignal` v0.2.3) | GPL-3.0 (LICENSE header read) |

Caveats:
- mautrix pins whatsmeow at `19d61352436f` (go.mod:29). I read HEAD, which is slightly newer. Behaviour I cite should be stable, but line numbers may drift against the pinned version.
- No AGPL/GPL code is reproduced. Behaviour is described in my own words. Identifiers, field names and endpoint strings are quoted.
- `WM:` is MPL-2.0 (file-level copyleft). Copying its `.proto` files or the binary token tables into our repo is licence-possible only if those files stay MPL-2.0 with notices. Re-deriving the facts independently is cleaner.

**Big picture.** Messenger E2EE chats are carried by a WhatsApp-multi-device-style stack run by Meta:
1. A separate websocket, `web-chat-e2ee.facebook.com`.
2. A Noise XX transport.
3. WhatsApp "binary XML" stanzas.
4. Signal-protocol sessions per device.
5. Messenger-specific protobuf layers inside.

Our existing LightSpeed gateway only lists these threads. The Messenger web session is used to get a short-lived token (the "CAT"). The CAT registers a companion device and authenticates the E2EE socket.

---

## 1. Device registration (ICDC fetch + register)

### 1.0 Inputs from the web session
The `MessengerWebInitData` bootstrap module has these fields (`MM: messagix/types/account.go:43-58`):
- `appId`
- `cryptoAuthToken.encrypted_serialized_cat` — the **CAT**, an opaque string
- `cryptoAuthToken.expiration_time_in_seconds`
- `userId`
- `sessionId`, `logoutToken`, `accountKey`

Our `crates/messenger-protocol/src/web_session/page.rs` currently parses `DGWWebConfig`, `SprinkleConfig`, `CurrentUserInitialData`, etc. A grep for `MessengerWebInitData`, `cryptoAuthToken` and `encrypted_serialized_cat` in `crates/` finds nothing.

**Gap 1:** parse `MessengerWebInitData.{appId,cryptoAuthToken}` from the bootstrap page.
- Its `appId` is a different value from `DGWWebConfig.appId`.
- I have not seen the real value. **Unverified:** that the bootstrap page of the account we have actually carries this module.

**CAT refresh** (`MM: messagix/e2ee-client.go:68-114`):
- Issue the GraphQL query `MAWCatQuery`, doc_id `29559957360285299`, empty variables (`MM: messagix/graphql/docs.go:67-71`).
- The response is `data.secure_message_over_wa_cat_query = {encrypted_serialized_cat, expiration_time_in_seconds}`.
- mautrix refuses to refresh a token that still has more than 23 h left (`e2ee-client.go:75-90`), and errors after repeated needless calls.
- The server asks for a refresh with connect-failure code 413 or 414 (`WM: types/events/events.go:213-214`) or an equivalent stream error. The refresh must finish before the socket reconnects.
- **Unverified:** CAT lifetime. The 23 h guard suggests about 24 h.

### 1.1 What is generated locally
Generated once per companion device (`WM: store/sqlstore/container.go:212-224`, `WM: util/keys/keypair.go`):

| Item | Detail |
|---|---|
| `NoiseKey` | Curve25519 keypair. Static key for the Noise handshake (§2). Priv is clamped. |
| `IdentityKey` | Curve25519 keypair, 32-byte public key. Signs prekeys and the ICDC list with **XEdDSA**-style Curve25519 signatures. |
| `RegistrationID` | Random `uint32` (whatsmeow uses `rand.Uint32()`). Encoded as 4 bytes big-endian on the wire. |
| `AdvSecretKey` | 32 random bytes. **Irrelevant for Messenger** (no ADV pairing). |
| `SignedPreKey` | `KeyID = 1`. Fresh Curve25519 keypair. Signature = identity key signing the **33-byte string `0x05 ‖ pub`** (`WM: util/keys/keypair.go:42-55`). |
| One-time prekeys | Generated on demand: 812 for the first upload, 50 per top-up (§2.4). Each has a 3-byte big-endian ID. |
| `FacebookUUID` | A random UUID v4 (`MM: e2ee-register.go:164-166`). Sent as `device_id`. Persist it. Native-login mautrix reuses the app's device id instead (`MM: connector/client.go:565-570`). |

### 1.2 HTTP flow
Endpoints (`MM: messagix/endpoints/facebook.go:33-35`):
- `https://reg-e2ee.facebook.com/v2/fb_icdc_fetch`
- `https://reg-e2ee.facebook.com/v2/fb_register_v2`

The Messenger-Lite native path uses `v.whatsapp.net` instead (`facebook.go:55-56`). That path is not relevant to a web session.

Both calls are `POST` with `Content-Type: application/x-www-form-urlencoded; charset=UTF-8` (`e2ee-register.go:80-123`). mautrix sends these headers:
- `accept-language: en-US,en;q=0.9`
- a Chrome `User-Agent`
- `sec-fetch-dest: empty`, `sec-fetch-mode: cors`, `sec-fetch-site: cross-site`
- `origin: https://www.facebook.com` (the base URL)
- `referer: <base>/messages/`

HTTP 401 maps to "unauthorized". mautrix treats that as "web session or CAT bad, do a full session reload" (`connector/client.go:~500`). Other non-2xx responses are errors. The body is JSON.

**Unverified:** whether the HTTP client's cookie jar (`c_user`/`xs`/`datr`) matters for these calls. mautrix uses the shared jar-carrying client, and `fb_cat` is in the body. It may be enough on its own.

**Step A: `fb_icdc_fetch`** (`e2ee-register.go:125-135`). Form fields:
- `fbid` = the user's numeric id
- `fb_cat` = the CAT
- `app_id` = `MessengerWebInitData.appId`
- `device_id` = the UUID

Response JSON (`:50-54`):
- `device_identities`: array of **base64url, unpadded** 32-byte identity public keys (`:56-70`). These are the account's existing E2EE devices.
- `icdc_seq`: integer, the identity-list sequence number.
- `status`.

**Step B: build the signed identity list** (`:158-199`):
1. If our identity public key is not already in the returned list, append it and **increment `icdc_seq`** (a TODO comment at `:179` questions whether to increment on re-registration).
2. Serialize protobuf `ICDCIdentityList`:
   - `seq`
   - `timestamp` (unix seconds)
   - `devices[]` (raw 32-byte keys, in order)
   - `signingDeviceIndex` (index of our own key)

   Proto: `WM: proto/waArmadilloICDC/*.proto` — `ICDCIdentityList{seq=1,timestamp=2,devices=3,signingDeviceIndex=4}`, `SignedICDCIdentityList{details=1,signature=2}`.
3. Sign those bytes with the identity key. The signature is the 64-byte Curve25519/XEdDSA signature with the same primitive as the signed-prekey signature. Wrap as `SignedICDCIdentityList`.
4. The list `ihash` (`:137-142`) is the first **10 bytes of SHA-256 over the concatenation of all 32-byte device keys sorted bytewise**.

**Step C: `fb_register_v2`** (`:200-239`). Form fields:

| Field | Value |
|---|---|
| `fbid`, `fb_cat`, `app_id`, `device_id` | as in step A |
| `e_regid` | base64 (**standard**, padded) of the 4-byte registration id |
| `e_keytype` | base64 of the single byte `0x05` (Djb type) |
| `e_ident` | base64 of the 32-byte identity pub |
| `e_skey_id` | base64 of the **3** low bytes of the 4-byte BE signed-prekey id (`[1:]`) |
| `e_skey_val` | base64 of the signed-prekey pub |
| `e_skey_sig` | base64 of its 64-byte signature |
| `icdc_list` | base64 of the `SignedICDCIdentityList` |
| `icdc_ts` | the timestamp used inside the list (unix seconds) |
| `icdc_seq` | the (possibly incremented) sequence |
| `ihash` | base64 of the 10-byte hash |

Response (`:72-78`): `{icdc_success?, product:"msgr", status:200, type:"new", wa_device_id:<int>}`. A non-200 inner `status` is an error.

The device's server-side address is then:
- JID `{user: <fbid>, device: wa_device_id, server: "msgr"}` (`:223-227`).
- Server string constant `MessengerServer = "msgr"` (`WM: types/jid.go:28`).

### 1.3 Must be persisted (per account)
- `NoiseKey`, `IdentityKey`, `RegistrationID`, `SignedPreKey` (+ its id/signature).
- `FacebookUUID`, `wa_device_id` (→ own JID), and the last identity-list state (`icdc_seq`, device list).
- The pre-key store, with a counter for "uploaded up to id N".
- All Signal session records, per remote address `(<fbid>, <deviceId>)`.
- Sender-key records, per `(group jid, sender address)`.
- Remote identity keys (trust-on-first-use).
- A dedup/replay record for already-processed message ids.

mautrix stores all of this in whatsmeow's SQL device store and keeps only `WADeviceID` in the login metadata (`MM: connector/client.go:552-592`).

**Re-registration hazards** (`MM: connector/handlewhatsapp.go:~143-170`):
- The server can answer with connect-failure 415 "not found", meaning the device is unknown. mautrix then deletes the local device and registers a new one.
- A comment in the code says every retry registers a **new** device, so mautrix retries once per connection.
- → Persist the device carefully. Never loop registration.

---

## 2. The E2EE socket

### 2.1 Endpoint and transport
- URL: `wss://web-chat-e2ee.facebook.com/ws/chat` (`MM: endpoints/facebook.go:33`; Instagram has its own host, not needed).
- HTTP upgrade headers (`WM: client.go:599-601`): `Origin: https://www.facebook.com` and a browser `User-Agent`.
- mautrix sets no cookies on the upgrade (`MM: e2ee-client.go:36-53`). `PrepareE2EEClient` only sets the UA, base URL and websocket URL. Authorisation therefore rides in the Noise payload, not in cookies (**unverified** that cookies are never needed).

Framing (`WM: socket/constants.go:27-37`, `socket/framesocket.go:~134-145`):
- The **first** frame sent is prefixed by the 4-byte connection header `'W','A',6,<dictVersion>`. `dictVersion` is the binary-token dictionary version from `WM: binary/token`.
- Every frame, including the first, has a 3-byte big-endian length before the payload. Max frame is 2^24.

### 2.2 Handshake: `Noise_XX_25519_AESGCM_SHA256`
Code: `WM: handshake.go:33-138` and `WM: socket/noisehandshake.go`.

Setup:
- Protocol name is `"Noise_XX_25519_AESGCM_SHA256\0\0\0\0"`. That is exactly 32 bytes, so it is used directly as the initial hash with no extra hashing. This matches the standard Noise rule for names of at most 32 bytes (zero-padded).
- Prologue = the 4-byte connection header, mixed into the hash.
- AES-GCM nonce is 12 bytes: 8 zero bytes plus a 4-byte big-endian counter (`WM: socket/noisesocket.go:72-76`). The counter resets to 0 after each key mix.
- HKDF-SHA256 yields 64 bytes: the first 32 become the new chaining salt, the second 32 the new cipher key. In `Finish`, the first 32 bytes are the write key and the second 32 the read key, both with counters starting at 0.

Messages (each is a protobuf `HandshakeMessage`, `WM: proto/waWa6`):
1. **Client → server `ClientHello{ephemeral}`.** A fresh 32-byte X25519 ephemeral public key.
2. **Server → client `ServerHello{ephemeral, static(encrypted), payload(encrypted)}`.** The client:
   - hashes the server ephemeral;
   - mixes `DH(e_client, e_server)`;
   - decrypts `static` to a 32-byte server static key;
   - mixes `DH(e_client, s_server)`;
   - decrypts `payload` to a **certificate chain** and verifies it (see below).
3. **Client → server `ClientFinish{static(enc), payload(enc)}`.** The client:
   - encrypts its Noise public key;
   - mixes `DH(noiseKey_priv, e_server)`;
   - encrypts the serialized `ClientPayload` (§2.3).

   This is textbook XX: `e` / `e,ee,s,es` / `s,se`.

Certificate chain check (`handshake.go:140-191`). A protobuf `CertChain` holds an intermediate and a leaf:
- The intermediate's details are signed by a **hardcoded 32-byte Curve25519 root key** (`WACertPubKey`, `handshake.go:30`). **Reuse it unchanged.** It is the WhatsApp noise root. **Unverified** whether Meta's E2EE servers present the same chain. They do in mautrix, because the same code runs.
- The leaf's details are signed by the intermediate's key.
- The leaf's `key` must equal the decrypted server static key.
- `issuerSerial` links must match, and `notBefore`/`notAfter` must be valid for both certs.
- All signatures are 64-byte Curve25519/XEdDSA verifies.

Implementation note on a library: `snow` can run this pattern. We would concatenate `e ‖ s_enc ‖ payload_enc` into snow's wire format and split again, and set the prologue to the header. The code is small enough (~100 lines) that hand-rolling with `x25519-dalek`, `hkdf`, `sha2` and `aes-gcm` is also reasonable. Either way, the first-frame header, the protobuf wrapping and the cert verification are ours. **Unverified:** that snow's output splits cleanly at fixed offsets here.

### 2.3 Client payload (authorisation)
Built by `getClientPayload` (`MM: e2ee-client.go:116-156`), a protobuf `waWa6.ClientPayload` (field numbers in `WM: proto/waWa6/*.proto`):

| Field | Value |
|---|---|
| `username` | the fbid as `uint64` |
| `device` | `wa_device_id` from registration |
| `fbCat` | the CAT string, as bytes |
| `fbUserAgent` | the Chrome user-agent string, as bytes |
| `product` | `MESSENGER` |
| `connectReason` | `USER_ACTIVATED` |
| `connectType` | `WIFI_UNKNOWN` |
| `passive` | `false` |
| `pull` | `true` |
| `userAgent.platform` | `BLUE_WEB` |
| `userAgent.releaseChannel` | `DEBUG` |
| `userAgent.appVersion` | 301.0.2 |
| `userAgent.device` | `"Chrome"` |
| `userAgent.manufacturer` | `"Linux"` (the OS name) |
| `userAgent.locale*` | `"en"` / `"en"` |
| `userAgent.mcc` / `mnc` | `"000"` / `"000"` |
| `userAgent.osVersion`, `osBuildNumber` | `""` |

So **the web session authorises the socket only indirectly.** The CAT in `fbCat` binds the Noise static key and device to the logged-in account.

### 2.4 After the handshake
- Everything after the handshake is a Noise-encrypted frame carrying a **WhatsApp binary node** (the token-dictionary XML encoding in `WM: binary/` — **not read here**; ours to build).
- Server → client first node is `<success …>` (`WM: connectionevents.go:~146-200`). Failure shows up as `<failure reason="…">` with these meanings (`WM: types/events/events.go:204-222`):
  - 401 logged out
  - 402 temp ban
  - 403 locked
  - 405 client outdated
  - 409 bad UA
  - 413/414 CAT expired/invalid
  - 415 device not found
  - 418 client unknown
  - 5xx server
- On success whatsmeow:
  1. Queries the prekey count (`<iq xmlns="encrypt" type="get"><count/></iq>`).
  2. If the server has fewer than 5, uploads a batch (812 on the very first upload, 50 later).
  3. Sends `<iq xmlns="passive" type="set"><active/></iq>`.
- Prekey upload IQ (`WM: prekeys.go ~L60-97`, `xmlns="encrypt" type="set"`) contains:
  - `registration` (4 bytes)
  - `type` (`0x05`)
  - `identity` (32 bytes)
  - `list` of `key` nodes (`id` 3 bytes BE, `value` 32 bytes)
  - one `skey` node (`id`, `value`, `signature`)
- Keepalive: IQ `xmlns="w:p" type="get"` to the server JID every 20-30 s with a 10 s timeout. A forced reconnect follows after 3 minutes of failures (`WM: keepalive.go:12-70`).
- Stream-level problems arrive as `<stream:error code=…>`:
  - `515` → reconnect.
  - `401` + `<conflict type="device_removed"/>` → the device was removed. The store must be wiped and we re-register.
  - `<conflict type="replaced"/>` → another connection took over. **Never run two connections for one device.**
  - `503` → auto-reconnect.
  - `413`/`414` → refresh the CAT.
  (`WM: connectionevents.go:~20-80`.)
- `<ib>` children `offline_preview` and `offline` bracket the delivery of the backlog queued while we were offline (`:~80-115`).

---

## 3. Receiving

### 3.1 Stanza shape
`<message id=… from=… [participant=…] [recipient=…] t=… [notify=…]>` with one or more `<enc v="3" type="pkmsg|msg|skmsg" [count=…]>` children, plus optional `<meta>`, `<unavailable>` and `<franking>` (`WM: message.go:44-70, 208-260, 301-505`).

Source mapping (`message.go:72-176`):
- `from` is a user JID when the chat is 1:1.
  - If `from.user` equals our own user (our other devices), it is "from me". Then `recipient` gives the chat. Otherwise `chat = from` without the device part.
- `from` ending in `@g.us` is a group. `participant` is the sender device JID.
- Sender and chat JIDs for Messenger use the server `msgr`. **Unverified:** whether `@s.whatsapp.net`/`@lid` servers ever appear for Messenger-only accounts. mautrix treats both `msgr` and the default user server as 1:1 (`MM: connector/chatinfo.go:39`).

If `<unavailable>` is present with no `<enc>`, the message was dropped server side and nothing can be decrypted.

### 3.2 Decryption per `<enc>`
(`WM: message.go:301-505, 590-670`.)
- **`pkmsg`:** a Signal `PreKeySignalMessage` (a protobuf in a version byte `0x33` envelope — see §8 for the wire format). It creates or updates the session with the sender device `(<fbid>, <deviceId>)` using our signed prekey and one-time prekey, consumes the one-time prekey, and decrypts the inner `SignalMessage`.
  - If the `<enc>` has `state="false"`, the session is *not* stored (a "stateless" prekey message).
- **`msg`:** a plain Signal `SignalMessage` on an existing session.
- **`skmsg`:** a Signal sender-key group message. The chain for `(group JID, sender address)` must already exist from an earlier SenderKeyDistributionMessage (§3.4).
- Version-3 `<enc>` bodies have **no outer PKCS-style padding** (`message.go:672-698`; only v2 is padded). v3 padding lives *inside* the protobuf `Integral.padding` field.
- After a successful decrypt, whatsmeow sends `<receipt id=… to=… [participant=…]/>` (`WM: receipt.go:285-302`). The `type` attr is `sender` for our own messages and `inactive` if no active receipts are enabled; otherwise there is no type, which means "delivered". On parse failure it sends `<ack … error=…>` instead (`message.go:~500`, `receipt.go:156-190`).
- On decrypt failure whatsmeow sends a retry receipt asking the sender to re-send. For Messenger the "ask phone" placeholder re-request is disabled (`WM: retry.go:410,426,455`).

### 3.3 Protobuf layers after decryption
Layer order, innermost last (`WM: armadillomessage.go:25-119`):

```
decrypted Signal plaintext
 └─ MessageTransport                      (WAMsgTransport.proto)
      ├─ payload.applicationPayload : SubProtocol{ payload:bytes, version:int }   version == 2 for Messenger
      │     └─ MessageApplication         (WAMsgApplication.proto)
      │           ├─ metadata  (franking key/version, quotedMessage, ephemeral, groupID, …)
      │           └─ payload.subProtocol : SubProtocolPayload
      │                 ├─ consumerMessage : SubProtocol{ payload, version == 1 }
      │                 │     └─ ConsumerApplication   (WAConsumerApplication.proto)
      │                 │           └─ payload.content : Content (oneof)
      │                 │                 ├─ messageText = WACommon.MessageText{ text, mentions…, commands… }
      │                 │                 ├─ extendedTextMessage{ text:MessageText, matchedText, canonicalURL, title, … }
      │                 │                 ├─ imageMessage / videoMessage / audioMessage / documentMessage / stickerMessage
      │                 │                 ├─ reactionMessage / editMessage / pollCreationMessage …
      │                 │                 └─ (applicationData.revoke = delete)
      │                 └─ armadillo : SubProtocol{ payload, version == 1 }   (XMA / location / metadata sync, etc.)
      └─ protocol.integral{ padding, DSM{ destinationJID, phash } }
         protocol.ancillary{ skdm{ groupID, axolotlSenderKeyDistributionMessage }, deviceListMetadata, icdc, backupDirective }
```

Constants (`WM: sendfb.go:38-43`, `WM: proto/waMsgTransport/extra.go:10`, `WM: proto/waMsgApplication/extra.go:11-12`):
- `<enc v="3">` — transport version.
- App payload version `2`.
- Consumer application version `1`.
- Armadillo application version `1`.

Version dispatch (`armadillomessage.go:57-65`): application payload version 2 → FB/Messenger path; version 3 → Instagram "instamadillo", which we can ignore.

**Extracting plain text for a normal text message:**
1. Decrypt the Signal message.
2. Decode `MessageTransport`; take `payload.applicationPayload` and check `version == 2`.
3. Decode the `payload` bytes as `MessageApplication`.
4. Read `payload.subProtocol.consumerMessage`; check `version == 1`; decode the `payload` bytes as `ConsumerApplication`.
5. Read `payload.content`:
   - `messageText.text`, or
   - `extendedTextMessage.text.text` (link previews).
6. Message id is the stanza's `id` attribute; the timestamp is `t`.

Reply context lives in `MessageApplication.metadata.quotedMessage`. Reactions and edits are `Content` variants keyed by `WACommon.MessageKey{remoteJID, fromMe, ID, participant}`.

Proto sources are `WM: proto/waMsgTransport/WAMsgTransport.proto`, `waMsgApplication/WAMsgApplication.proto`, `waConsumerApplication/WAConsumerApplication.proto` (Content oneof at ~L40-60), and `waCommon/WACommon.proto` (`MessageText` L43-48, `SubProtocol` L50-53, `MessageKey` L11-16). These protos are MPL. For text-only we need a **tiny subset** (about 10 messages), so re-declaring the field numbers ourselves is easy. Check them against the originals.

### 3.4 Sender keys (groups)
(`WM: message.go:644-670, 700-714`, `WM: armadillomessage.go:34-40`.)
- Each group sender device owns a **sender key chain** per group. It is delivered to us as an `Ancillary.skdm{groupID, axolotlSenderKeyDistributionMessage}` **inside a 1:1 `pkmsg`/`msg` payload**. It is not a separate stanza.
- On receiving an skdm we create or replace the sender-key state for `(group JID string, sender address)`.
- `skmsg` bodies then decrypt with that state.
- Groups exist in two shapes: a `g.us` JID, and a thread of type 16. Group metadata (members) must come from an IQ (`GetGroupInfo`, `MM: chatinfo.go:~35`). **Unverified:** the exact IQ for Messenger groups.

---

## 4. Sending text

Code path: `WM: sendfb.go:48-215` (entry), 349-376 (DM), 231-340 (group), 457-676 (node build and per-device encrypt). mautrix wiring is `MM: connector/handlematrix.go:85-104`.

### 4.1 Ids
- mautrix uses a decimal **OTID** as the message id: `(unix_ms << 22) | (counter << 12) | 42` (`MM: messagix/methods/methods.go:29-41`). The id may come from the LightSpeed/Matrix transaction.
- whatsmeow's default id is WhatsApp-style (`3EB0…`). It is not used for Messenger.
- **Unverified:** whether the server rejects other formats. Use the OTID format.

### 4.2 Build the application message
1. Put the text in `ConsumerApplication{payload.content.messageText{text}}`. Marshal it into a `SubProtocol{payload, version=1}`.
2. Wrap in `MessageApplication` with `payload.subProtocol.consumerMessage`, `futureProof = PLACEHOLDER`.
3. Set `metadata.frankingKey = 32 random bytes` and `frankingVersion = 0`.
4. Compute `frankingTag = HMAC-SHA256(frankingKey, serialized MessageApplication)` (`sendfb.go:94-110`). It goes in the stanza as `<franking><franking_tag/>`. It is for abuse-report verification and the server may require it. **Unverified:** whether sends fail without it.
5. Marshal `MessageApplication` to bytes (`messageApp`).

### 4.3 Device list lookup
- 1:1: the participant set is `{peer user, own user}`. Own user's other devices must also receive the message, so they show it in the phone's chat (`sendfb.go:349-376`).
- Query: `<iq xmlns="fbid:devices" type="get" to="s.whatsapp.net"><users><user jid="<fbid>@msgr"/>…</users></iq>`, batched 15 JIDs per call (`WM: user.go:826-869`).
- The response has per-user `<devices dhash=…>` with `<device id=N/>` children (`user.go:807-824`). Build device JIDs `<fbid>:<N>@msgr`.
- Drop our own device from the fan-out. Cache by user; re-query when the server's returned `phash` differs from ours (`sendfb.go:196-210`).
- whatsmeow ignores identities and the ICDC blob in this response (TODO comments). **Unverified:** whether we should validate them.

### 4.4 Session setup
- For each target device without a stored session, request its prekey bundle: `<iq xmlns="encrypt" type="get"><key><user jid="<jid>" reason="identity"/>…</key></iq>` (`WM: prekeys.go:124-158`).
- The response has per-user `registration` (4 bytes), `identity` (32 bytes), optional one-time `key` (`id` 3 bytes, `value` 32 bytes) and `skey` (`id`, `value`, `signature` 64 bytes). One-time prekeys can be absent (`prekeys.go:~180-232`).
- Run X3DH as initiator, verifying the signed-prekey signature with the identity key.
- Remote identity: trust on first use. Identity changes surface as a "key changed" error. whatsmeow's `AutoTrustIdentity` simply clears the stored identity and retries.

### 4.5 Per-device encryption
For each target device (`sendfb.go:545-676`):
1. Build `MessageTransport{ payload{applicationPayload{payload=messageApp, version=2}, futureProof=PLACEHOLDER}, protocol{ integral{padding=random 1-15 bytes, DSM}, ancillary{…} } }`.
   - `DSM{destinationJID=<peer jid>, phash=""}` is included **only for our own other devices** (so they know which chat it belongs to).
   - Padding is `n` bytes, each equal to `n`, where `n` is random 1-15 (never 0). See `message.go:690-698`.
2. Serialize and Signal-encrypt with that device's session. The result is a `PreKeySignalMessage` (while the session is not acknowledged) or a `SignalMessage`.
3. Emit `<to jid="<device jid>"><enc v="3" type="pkmsg|msg"> ciphertext </enc></to>`.
- `mediatype` attributes on `<enc>` are needed only for media. Text has none.
- For Messenger, whatsmeow does **not** attach `<device-identity>` to `pkmsg` stanzas (`WM: send.go:1434`, `:1097`). There is no ADV identity.

### 4.6 The stanza
```
<message id="<otid>" type="text" to="<peer>@msgr">
  <participants> <to jid=…><enc …/></to> … </participants>
  [<meta decrypt-fail="hide"/>]        (reactions, edits, poll votes)
  <franking><franking_tag>…</franking_tag></franking>
  <trace><request_id>16-byte uuid</request_id></trace>
</message>
```
- `type` is `text` for text, `media` for attachments, `reaction` for reactions.
- `edit="1"`/sender-revoke style attrs mark edits and deletes (`sendfb.go:~400-440`).
- Group sends additionally carry `phash`, a `<enc type="skmsg">` whose body is the sender-key ciphertext, and an skdm to every participant device lacking our chain. Use `participants`' `<to>` nodes for those skdm carriers.

### 4.7 Ack
The server answers with an `<ack id=<same id> class="message" …>` carrying `t`, optional `server_id`, optional `phash` and optional `error` (`sendfb.go:151-215`, via a response waiter keyed by `id`). Timeout default is `defaultRequestTimeout`. A mismatching `phash` means our device list was stale. Drop the cache and retry later. Disconnect nodes trigger a re-send of the same bytes.

Serialize sends: whatsmeow takes a global send lock (`sendfb.go:~123-130`) because concurrent sends cause session-state races.

mautrix also uploads sent messages to Meta's encrypted history "Minos" backup (`MM: connector/history_upload.go`, `handlematrix.go:107`). This is optional (§6) and not needed for the message to be delivered.

---

## 5. Thread mapping

- LightSpeed thread types (`MM: messagix/table/enums.go:264-278`):
  - 7 `TINCAN_ONE_TO_ONE` and 13 `TINCAN_ONE_TO_ONE_DISAPPEARING` are the older "secret conversation" E2EE.
  - 8 `TINCAN_GROUP_DISAPPEARING` is the matching group type.
  - **15 `ENCRYPTED_OVER_WA_ONE_TO_ONE` and 16 `ENCRYPTED_OVER_WA_GROUP`** are the current E2EE chats carried on this socket.
  - `IsWhatsApp()` is true only for 15 and 16 (`enums.go:255-262`).
- **Unverified:** whether types 7, 8, 13 are served by this same socket today. mautrix routes only 15 and 16 to E2EE (`handlematrix.go:85`). Treat 7/8/13 as legacy and check live.
- E2EE JIDs: 1:1 is `<fbid>@msgr` (default user server is also accepted); group is `<id>@g.us` (`MM: connector/chatinfo.go:30-40`, `metaid/dbmeta.go:119-139`).
- mautrix keys portals by `jid.User` (`MM: metaid/ids.go:38-40`). It also keys ordinary LightSpeed threads by the decimal `ThreadKey` (`ids.go:42-44`). Both land in the same string space.
  - So for native type-15/16 threads, **`ThreadKey` equals the JID's user part** (the contact fbid for 1:1, the group id for groups). I infer this from mautrix's code, but never saw it spelled out. **Unverified.**
- **Hybrid threads** (`MM: connector/handlemeta.go:283-318, 885-890`; `table/threads.go:731-759`):
  - LightSpeed tables `LSUpdateThreadAuthorityAndMappingWithOTIDFromJID {ThreadJID, ThreadKey}` and `LSVerifyHybridThreadExists {ThreadKey, ThreadJID, ThreadType, IsGroupThread, …}` map an old non-E2EE `ThreadKey` to the E2EE `ThreadJID`.
  - When such a mapping exists, events on the old key are routed to the E2EE JID. The old FB key is kept in metadata for message-request handling and for deleting the legacy thread.
  - **Our gateway code should decode both tables.**
- Direction of lookup for the UI: inbound E2EE messages carry a JID → `thread_key = jid.user` (after applying the hybrid map in reverse if needed). Outbound: the thread's type is 15/16 → build the JID from the thread key (server `msgr` for 15, `g.us` for 16).
- LightSpeed does not carry E2EE message bodies. Message list, previews and sync cursors for these threads therefore come only from this socket (and from history restore, §6).

---

## 6. Secure history (6-digit secure-storage PIN)

**Receiving new messages does not need it.** The registration and receive paths in §1-§3 never touch the history client. mautrix's own login step tells the user: "Enter your Messenger secure storage PIN to restore encrypted chat history. Leave it empty to continue without restoring history." (`MM: connector/login_history.go:23-45`, PIN regex `^[0-9]{6}$`). The PIN field is `Optional`. mautrix also skips history when `E2EEBackfill` is off (`login_history.go:~50`).

What history restore does (`MM: messagix/securehistory/*`):
1. **Find the backup** (GraphQL `useMWEncryptedBackupsFetchBackupIdsV2Query`, field `xfb_backup`). It returns a backup id and "virtual devices"; the `HSM`-type one is the PIN vault (`vesta.go:44-102`).
2. **PIN → recovery code via OPAQUE against Meta's HSM ("Vesta").**
   - `…LoginProviderInitQuery`, then `…BeginLoginMutation` (client sends OPAQUE message L1, gets L2), then `…FinishLoginMutation` (client sends L3) (`vesta.go:104-158`).
   - The server's RSA and Ed25519 keys are verified against four hard-coded RSA roots in `securehistory/roots.go`. OPAQUE responses are Ed25519-signed.
   - The result is a 40-byte **recovery code**: first byte `'1'` or `'2'`, second byte a sub-version, then secret material.
   - The server tracks wrong attempts. When they run out the PIN is blocked and the user must reset it in the Messenger app (`MM: loginerrors/…:28`, `HistoryPINLimit`). **A wrong guess burns a retry. Never auto-retry the PIN.**
3. **Recovery code → virtual device** (`device.go:116-159`).
   - HKDF-SHA256 over the secret slice with info `BackupRecoveryCode_v<ver>_<sub>_<ownerId>` → device id plus blob key.
   - Query `EBAddDeviceGraphQLEBFetchVirtualDeviceInfoQuery` for that device.
4. **Enroll our device as a backup reader** (`enrollment.go`) via `EBAddDeviceMutation`. This sends our public keys and signatures (epoch storage/auth keys, an "armadillo" key, etc.). It is a **new server-visible device registration**.
5. **Derive epoch keys** (`epochs.go`) and **fetch encrypted message ranges** (`EBMessageRangeQueryForThreadsQuery`).
6. **Decrypt "Minos" messages** (`minos*.go`) with hybrid HPKE (X25519 + ML-KEM-768). Each message is wrapped in an "echo" format (`echo.go`) that decodes back into the same Consumer/Armadillo protobufs as §3.
   - Uploading our sent messages to the backup uses the same machinery: `EBMinosFetchContactKeysQuery` and `EBMinosUploadMessagesMutation`.

Cost to implement: OPAQUE (the mautrix package pins an old 2021 `bytemare/opaque` draft, so draft-version compatibility with crates such as `opaque-ke` is **unverified** and likely a problem), ristretto255, HPKE, ML-KEM-768, RSA/Ed25519 verification, and six undocumented GraphQL doc_ids. Defer this entirely. Without it, E2EE history before registration is simply not available.

---

## 7. Visible side effects on the account

What the sources show:
- **A new E2EE device** appears in the account's identity list and gets a `wa_device_id`. The signed `ICDCIdentityList` published at registration includes our identity key, with `icdc_seq` incremented (`e2ee-register.go:176-199`).
  - Peers' clients learn about it through the `fbid:devices` query and start fanning out to it.
  - Our own phone also sees us as another device. Our sends reach it as DSM copies (§4.5).
- **Re-registration creates yet another device.** mautrix warns that each retry registers a new device and caps itself at one retry (`MM: handlewhatsapp.go:~143-150`). Logout in whatsmeow removes the device explicitly: `<iq xmlns="fbid:devices" type="set"><remove id=N><identity>…</identity></remove></iq>` (`WM: client.go:~781-795`). We should do this on explicit sign-out.
- **Server can evict a device:** stream error 401 `device_removed`, or connect-failure 415 (`WM: connectionevents.go`). Treat as "register again, once".
- **Delivered receipts** go out automatically for each decrypted message (§3.2), so senders see "delivered". Read receipts and typing are separate nodes not covered here.
- `<active/>` after connect marks the device active (`connectionevents.go:~192`, `SetPassive`). **Unverified:** whether this suppresses phone push notifications while we are connected. Plausible, since this is WhatsApp-style `passive` semantics.
- **History enrollment (§6 step 4)** is a second kind of registration (a backup "device") and consumes PIN attempts.

Not in the sources (**unverified, test with a throw-away account only**):
- Whether Messenger shows an in-chat notice like "X's security code changed" or "new device added".
- Whether contacts or the user get a push or e-mail for a new device.
- The per-account device limit for E2EE companions. WhatsApp allows 4 companions; the Messenger number is unknown.
- Whether `datr`/`xs` cookie reuse from a non-browser client raises account-integrity checks. mautrix imitates Chrome headers (`MM: messagix/useragent/`).

---

## 8. Rust building blocks and licences

Licences below are **from memory unless noted. Verify with `cargo deny`/crates.io at adoption.**

| Need | Candidate | Licence | Verdict |
|---|---|---|---|
| WS client | `tungstenite` (already a dep) | MIT/Apache-2.0 | OK |
| Noise XX | `snow` | Apache-2.0 OR MIT | OK. Or hand-roll (~100 lines) on `x25519-dalek`, `hkdf`, `sha2`, `aes-gcm` |
| AES-GCM, HKDF, HMAC, SHA-2, AES-CBC | RustCrypto (`aes-gcm` is already a dep) | MIT/Apache-2.0 | OK |
| X25519 | `x25519-dalek` | BSD-3-Clause | OK |
| Curve25519/Ed25519 primitives | `curve25519-dalek`, `ed25519-dalek` | BSD-3-Clause | OK |
| **XEdDSA** sign/verify (Curve25519 key signatures: prekey sig, ICDC list, WA cert chain, sender-key messages) | not in a mainstream crate. A crate named `xeddsa` may exist. | **unverified** | **Write ourselves** on `curve25519-dalek`. Montgomery key → Edwards with sign bit 0, then Ed25519-style verification. For signing, use the XEdDSA algorithm (random nonce prefix from the Signal spec). About 100 lines. Port against the Go `ecc` package's test vectors. |
| Protobuf | `prost` (+ `prost-build`) | Apache-2.0 | OK. Commit generated code or a `build.rs`. A text-only subset is ~15 messages. |
| WA binary XML codec (token dictionaries, JIDs, nibble/hex packing) | none | n/a | **Write ourselves.** Reference is `WM: binary/` (MPL-2.0; not read in this pass). |
| **Signal protocol** (X3DH, Double Ratchet, `PreKeySignalMessage`/`SignalMessage`, sender keys) | `libsignal` (signalapp) | **AGPL-3.0** | Not used: the Signal layer is written from the public specs. |
| | `go.mau.fi/libsignal` (Go port used by whatsmeow) | **GPL-3.0** (LICENSE read) | **Unusable as a source to port.** |
| | `libsignal-protocol-c`, `libsignal-protocol-java` | GPL-3.0 | Unusable. |
| | `vodozemac` | Apache-2.0 | Olm/Megolm, **not wire-compatible** with Signal. Not usable. |
| OPAQUE (history only) | `opaque-ke` | MIT/Apache-2.0 | Draft-version compatibility with Meta's HSM is **unverified**. |
| HPKE/ML-KEM (history only) | `hpke`, `ml-kem` | various, unverified | Defer. |

**What we must write ourselves: the Signal stack** (clean-room from public specs, not by porting the GPL/AGPL code). Scope: roughly 1.5-2.5 kLOC plus tests.
- **Specs.** Signal's public X3DH and Double Ratchet documents, plus the protobuf definitions. The `WhisperTextProtocol` proto is also embedded in the GPL Go port (`LS: serialize/WhisperTextProtocol.proto`). Field numbers are interoperability facts, but derive them from captured test vectors rather than copying the file. **Unverified:** the licence status of Signal's published spec text.
- **Session state and wire format** (facts to confirm against test vectors; I recalled them and spot-checked only some in `LS:`):
  - Ciphertext version is 3, byte `0x33` before the protobuf (`LS: protocol/CiphertextMessage.go:14`).
  - HKDF label for the initial secret is `"WhisperText"` (`LS: ratchet/Ratchet.go:78,144`). The master secret starts with 32 bytes of `0xFF` (`Ratchet.go:21`) followed by the DH outputs.
  - Message keys use label `"WhisperMessageKeys"`; the root ratchet uses `"WhisperRatchet"`. **Unverified here.**
  - `SignalMessage` MAC: HMAC-SHA256 truncated to 8 bytes over `(sender identity ‖ receiver identity ‖ serialized message)`. Identity keys are the 33-byte `0x05`-prefixed form. **Unverified details.** Confirm against `LS: protocol/SignalMessage.go:85-217`.
  - Sender-key chain: message key derived with seed byte `0x01`, chain key advanced with seed `0x02` (`LS: groups/ratchet/SenderChainKey.go:8-9`). The derived 48 bytes use an HKDF label I did not read (`SenderMessageKey.go:14`).
  - `SenderKeyMessage` carries a 64-byte XEdDSA signature (`LS: protocol/SenderKeyMessage.go:86`).
- **Testing approach.** There is no permissive oracle. Interop verification needs either (a) captured ciphertexts from a throw-away account run through a reference build in a separate scratch environment, or (b) Signal's published test vectors. Plan for (a).

**Licence hygiene.** Keep the clean-room Signal module in its own crate. Record the spec sources. Do not have anyone paste from `LS:`/`MM:`. If we copy `WM:` protos or token tables, keep those files MPL-2.0 with the header.

---

## 9. Existing code and gaps

Read-only skim of `crates/messenger-protocol/src/`:
- `web_session/page.rs` parses the bootstrap module table, but not `MessengerWebInitData` (**Gap 1**).
- `gateway/*` and `lightspeed/*` handle thread listing. They do not decode the hybrid-mapping tables (**Gap 2**, §5).
- There is no GraphQL call for `MAWCatQuery` (**Gap 3**). Check how `web_session/graphql.rs` builds requests (`fb_dtsg`, `lsd`, `jazoest`, `doc_id`) and add the new doc.
- The crate depends on `aes-gcm`, `tungstenite`, `rand` and `rsa` already. New deps would be `x25519-dalek`, `curve25519-dalek`, `hkdf`, `hmac`, `sha2`, `prost`.

---

## 10. Risks, unknowns, and live checks

Unknowns worth burning a throw-away account on (all need explicit approval, none were done):
1. **Registration acceptance from a non-mautrix client.** Does `fb_register_v2` accept our fields, given `appId` and the CAT from our own bootstrap parse? Does it need the cookie jar? Does the account get any notice?
2. **Handshake + cert chain** against `web-chat-e2ee.facebook.com`. This is cheap and low risk. A failure shows up as a `<failure reason=…>` code or a closed socket.
3. **Signal wire-compat.** A single decrypted `pkmsg` from a real contact would prove the clean-room Signal module. Do it first, offline, from a capture.
4. **`ThreadKey == jid.user`** for types 15 and 16, and what 7, 8 and 13 do.
5. **Device limits, notices and active/passive effects** (§7).
6. **Franking tag necessity**, message-id format, and whether sends need `trace`.

---

## 11. Suggested build order

1. **Parse `MessengerWebInitData` + `MAWCatQuery` refresh** (§1.0). Pure HTTP, no device state, works offline against fixtures.
2. **Crypto primitives:** XEdDSA sign/verify, X25519, and the Noise XX transport with the cert-chain check. Unit-test against the WA binary frames above.
3. **WA binary-node codec** (tokens, JIDs, IQ helpers) plus the framing layer. Test with recorded fixtures.
4. **Device store + ICDC register** (§1), behind a hard "register at most once" guard. Persist before first use of the socket. (Live; needs approval.)
5. **Connect to the socket**: prekey upload, passive/active, keepalive, failure/conflict handling (§2).
6. **Signal clean-room module** (X3DH responder first, then Double Ratchet, then initiator for sends, then sender keys). Test with captured vectors.
7. **Receive path:** `pkmsg`/`msg` decrypt, then the transport → application → consumer decode and text extraction (§3), receipts and acks. Map to thread keys (§5).
8. **Send path:** `fbid:devices`, prekey fetch, fan-out with DSM to own devices, ack handling (§4). 1:1 first, then groups with sender keys.
9. **Hybrid-thread mapping, edits/reactions, media** later.
10. **Secure history last, only if wanted** (§6).
