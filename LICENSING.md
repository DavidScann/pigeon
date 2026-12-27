# Licensing

Pigeon, a Messenger client.
Copyright (C) 2026 DavidScann <davidscann@saltcute.moe>

Pigeon is free software: you can redistribute it and/or modify it under the terms of the GNU Affero
General Public License as published by the Free Software Foundation, either version 3 of the License, or
(at your option) any later version. It comes without any warranty. The full text is in [LICENSE](LICENSE).

## Parts by others

| Part | From | License |
| --- | --- | --- |
| `crates/messenger-history/src/copies.rs`, `crates/messenger-history/src/enrol.rs` | Written by following [mautrix/meta](https://github.com/mautrix/meta), copyright (C) Tulir Asokan and the other mautrix-meta authors | AGPL-3.0-or-later |
| `crates/messenger-e2ee/src/tokens.rs` | Tables from [whatsmeow](https://github.com/tulir/whatsmeow), copyright Tulir Asokan and contributors | [MPL-2.0](crates/messenger-e2ee/LICENSE-MPL-2.0) |
| `crates/messenger-history/src/pin.rs` | Written by following [bytemare/opaque](https://github.com/bytemare/opaque) and its `voprf` and `cryptotools`, copyright (c) 2020 Bytemare | [MIT](crates/messenger-history/LICENSE-MIT-opaque) |
| The emoji and their names in `EmojiCatalog.java` | Unicode's emoji-test.txt and CLDR annotations, copyright © 1991-2025 Unicode, Inc. | [Unicode License v3](THIRD-PARTY-NOTICES.txt) |
| `apps/desktop/src/input.rs` | Started from GPUI's example `input.rs`, copyright Zed Industries, Inc. | [Apache-2.0](apps/desktop/THIRD-PARTY-NOTICES.txt) |
| The line icons in `apps/desktop/assets/icons` | [Lucide](https://lucide.dev), copyright (c) Lucide Icons and Contributors, some from Feather, copyright (c) Cole Bemis | [ISC and MIT](apps/desktop/assets/icons/LICENSE-ISC-lucide) |

The libraries built into the app, with their notices and licenses, are in
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt), and for the desktop app in
[its own](apps/desktop/THIRD-PARTY-NOTICES.txt). Pass that file on together with the app.

## Using my code under other terms

You never need to ask to use Pigeon under the AGPL. If you want to use my parts in a project that can't
follow the AGPL, write to davidscann@saltcute.moe first and say which parts and what for.

"My parts" are the code, documents and artwork in this repository whose copyright I, DavidScann, hold. They
are not:

- the parts by others in the table above;
- what other contributors wrote, unless they agree too;
- libraries Pigeon uses, which have licenses of their own.

This is an offer to talk, not a permission. Until I give you one in writing, naming the parts and the terms,
the AGPL is the only license you have. A permission is for whoever it names, and changes nothing for anyone else.

## Contributions

Contributions are accepted under AGPL-3.0-or-later. You keep the copyright to what you write.
