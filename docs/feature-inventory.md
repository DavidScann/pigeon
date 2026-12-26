# Feature inventory: Messenger 589 for Android against this app

**179 rows covering 118 implemented, 33 partial and 28 missing features.** Inventory based on the code on 2026-12-24. Device observations are recorded separately in the Android notes.

How to read it:

- **State:** yes, partly (the text says what lacks) or no. “Yes” means the control and the path behind it exist, not that it was seen working live.
- **Proof:** our file and line, or `ref “…”`, English wording in the reference app. Wording proves the text ships, not that the feature is switched on for any account or region.
- **Needs:** — nothing; offline (buildable from known facts); facts (no public protocol facts known to this project); live (built or buildable, a live check is missing); owner (a decision or approved action); outside (ads, shops, payments, AI, Meta-only).
- † marks a row whose wording may come from a test or from old code.

Encrypted and unencrypted chats differ often; “plain” below means unencrypted.

## Ten most used gaps that can be built offline

Written before N31 to N34, which built all ten. The order is a judgment about everyday use, not a measurement. Sizes: S is under a day of agent work on known code, M touches several layers.

| # | Gap | Size | What is known |
| --- | --- | --- | --- |
| 1 | Send several photos, videos or files at once | M | The picker asks for one file. Sharing into the app already sends several one after another (`ForwardFlow`); Android's picker has a multiple mode. |
| 2 | Play voice messages in the conversation, with speed | M | Playback exists (`ChatPlayer`) but opens in a dialog. Android's player can set speed. |
| 3 | Hold the microphone to record, release to send, slide to cancel | S | Recorder, review step and send path exist; only the gesture is new. |
| 4 | Mark a chat unread from the chat list | S | Local unread marking exists for the offline inbox. Keep it on this device: the one known server task has a doubtful watermark (R12 §4). |
| 5 | “Typing…” in the chat list, and who is typing in a group | M | Typing already arrives on both routes; the call to Java returns only yes or no. The sender's ID must be carried through. |
| 6 | GIFs, stickers and pictures from the keyboard or clipboard into the composer | S | Android's content-insert API on the edit box; the attachment confirm and send path exists. |
| 7 | Show a line for received encrypted view-once, location, contact, poll and invite messages | S | These are recognised and then dropped, so the chat silently misses a message. A placeholder needs no new protocol facts; showing their content is separate work. |
| 8 | Unread filter on the chat list | S | Unread counts are already on every row. |
| 9 | Notification bubbles | M | Android conversation APIs; the per-chat shortcuts they require exist (`ChatShortcuts`). |
| 10 | Open `m.me` and `fb-messenger://` links in the matching chat | S | The reference package accepts both (`docs/native-android.md`). Numeric IDs only; a username would need a lookup with no known request. |

## Chat list

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Recent chats with picture, name, preview and time | **yes** | `NativeInboxAdapter.java:1272` | — |
| Unread dot and bold row | **yes** | `NativeInboxAdapter.java:1274` | — |
| Muted marker on a row | **yes** | `NativeInboxAdapter.java:1280` | — |
| Draft shown in the row | **yes** | `NativeInboxAdapter.java:1298` | — |
| Load older chats | **partly**: saved chats page; more from the server is asked for only in limited rounds | `NativeInboxView.java:465`, `history.rs:19` | live |
| Long press a chat: mute, delete, leave, block, info | **partly**: no report | `ChatDetails.java`, `WebChatTools.java` | facts, live |
| Swipe a chat for actions | **yes**: a swipe opens the row's own menu | `SwipeRow.java` | — |
| Mark a chat read or unread | **yes**: unread also reaches the account, except for a restricted person's chat | `ChatDetails.java`, `gateway/unread.rs` | live |
| Search box and people scroll away with the chats | **yes** | `ListStage.java` | live |
| Unread filter | **yes** | `NativeInboxView.java:417` | — |
| Archive a chat | **yes**: plain and encrypted, with unarchive | `ChatManageFlow.java`, `gateway/archive.rs` | live, facts |
| Archived chats list | **yes** | `SettingsRows.java:92` | live |
| Pin a chat to the top | **partly**: pinned here and asked of the account; pins made on another device are not known, and the December 24 check found no pinned flag in the thread rows Messenger sends this client | `inbox_pinned_chats.rs`, `web_connector/pinned_chats.rs` | live |
| Message requests and Spam lists | **yes** | `SettingsRows.java:90`, `SettingsRows.java:91` | live |
| “Typing…” in a row | **yes** | `NativeInboxAdapter.java:214` | live |
| Active-now dot and row of active people | **partly**: dots for people match Messenger's list (compared live December 24); a group's dot shows only for members you also have a chat with, as Messenger answers this client about contacts only | `ActiveRow.java`, `web_connector/presence.rs` | live |
| Notes row above chats | **partly**: behind Settings, Experimental (off by default). Words, songs, rings, faces, active people first, in the order of Messenger's own formula; the own entry comes first and can write a note (60 characters, audience shown and changeable) or delete it; a tap on a note opens it as a sheet of its own, where its song plays (30 seconds, over and over) and it can be answered in its owner's chat; a tap on the picture opens stories. The account's own note is read as well, and a new one stands in the row while it is posted. A note can have a song: suggested or searched for, with the 30 seconds chosen as in Messenger's own trimmer: a line of the whole song, and under it the song close up in a frame that fills as it plays. The bars are the song's real loudness, and move with it. A note, and one being written, is a slip of paper over its owner's picture, with the song's cover; rings in the cover's color open with the bass, and four bars show the low to the high tones. Messenger's own best parts (three a song) are dots to tap or to catch on, and it opens on the best one. Songs can be heard from the list. Songs play as they come, a piece at a time: about two seconds to the first sound at 47 KB/s. A note with both shows its song over the picture and its words in a second box under it, in the row, in the sheet and while it is written. The web answer leaves out the cover of a friend's song, so it is looked up in the song search by the song's number when the note is opened. Web logins are told that a note is a GIF but not which, and get empty lists for its colors and other parts (`mood_halo_colors`, `status_elements`; seen on an own note on December 26), so a GIF note says "GIF" and colored rings are missing. No list of saved songs, no custom audience. Posting with and without words, and deleting, tried live on December 26; answering a note was not | `StoryRow.java`, `NoteSheet.java`, `NoteSong.java`, `SongPicker.java`, `MediaPieces.java`, `SongTimeline.java`, `SongShape.java`, `SongBands.java`, `NoteStage.java`, `NotePaper.java`, `StoryFeed.java`, `StoryCompose.java`, `web_connector/stories.rs` | live |
| Stories row or Stories tab | **partly**: the same row opens photos and videos full screen (tap on and back, hold to stay, next person), with the seven reactions and an answer box; a photo can be added to the own story and own ones deleted. No tab, no videos, text or stickers of our own, no list of who saw it, audience shown but not changed. Telling the owner it was seen follows "Allow sending" and "Typing and read receipts". Nothing that posts has been tried live | `StoryScreen.java`, `StoryPhoto.java` | live |
| Instants (QuickSnap) | **no**: only the phone app's own login can ask for them; the web client has no request for them, and the web login is refused the app's (tried December 26, read only) | — | owner |
| Bottom tabs and side menu | **yes**: Chats and Menu tabs with unread and request counts; no Stories or Notifications tab | `MainTabs.java`, `TabRules.java` | — |
| Pull down to refresh | **yes**: reads the saved list again and retries a lost connection at once | `PullRefresh.java`, `MessengerSyncService.java` (`hurry`) | live |
| Connection state shown | **yes** | `SettingsRows.java:21` | — |

## Search and new message

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Search saved chats by name, member or preview | **yes** | `NativeInboxView.java:854` | — |
| Search all saved message text | **yes** | `NativeInboxView.java:851` | — |
| Server search of all chats' messages | **yes**: chats with their number of matches, beside the messages saved here | `ServerSearch.java`, `web_connector/message_search.rs` | live |
| Server search for people | **yes** | `NewMessage.java:162` | live |
| Search for Pages, businesses and groups | **no**: people only | `NewMessage.java:161` | facts |
| Recent searches | **yes**: on this phone, can be cleared | `RecentSearches.java`, `RecentPanel.java` | — |
| Suggested people before typing | **yes**: from saved chats | `NewMessage.java:52` | — |
| Start a one-to-one chat | **yes** | `NewMessage.java:341` | live |
| Create a group | **yes**: plain groups | `ChatManager.java:548` | live |

## Conversation

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| History with own and others' bubbles, sender pictures and names | **yes** | `NativeInboxAdapter.java:201` | — |
| Older history from the server | **partly**: plain chats page; encrypted chats page from the secure storage once restored with the PIN, seen live | `NativeInboxView.java:465`, `web_connector/restore.rs` | owner, live |
| Time stamps between messages and on tap | **yes** | `NativeInboxAdapter.java:43` | — |
| Jump to latest button | **yes** | `LatestButton.java:20` | — |
| Swipe a message to reply | **yes**: starts anywhere in the row, allows a slant, vibrates at the reply point; in photos shown together all of them move, and the one under the finger is answered | `ReplySwipe.java` | live |
| Tap a quote to jump to the original | **yes** | `NativeInboxAdapter.java:293` | — |
| Sending, sent, delivered and seen marks | **yes**: delivery never observed live | `StateMark.java:14` | live |
| Who has seen a group message | **yes** | ref “Seen by %s”, `NativeInbox.java:175` | live |
| Incoming typing indicator | **yes**: a bubble with moving dots, names in a group | `TypingDots.java` | live |
| Big emoji | **yes** | `EmojiText.java:16` | — |
| Tappable web links | **yes** | `ChatLinks.java:45` | — |
| Tappable phone numbers, emails and street addresses | **yes**: addresses where Android's own classifier is sure (Android 9 and later) | `ChatLinks.java`, `StreetAddresses.java` | — |
| Select part of a message's text | **yes** | `NativeInboxAdapter.java:590` | — |
| Link preview cards received | **yes** | `LinkCardView.java:16` | live |
| Link preview on links we send | **yes**: plain chats ask the server for one; in encrypted chats the phone opens the page itself, as Messenger's does, shows the card above the box with a way to take it off, and sends it in Messenger's own form. Seen in official Messenger alone, with words and as a reply. None for a text with mentions or a forwarded card | `link_page.rs`, `link_preview.rs`, `LinkDraftRow.java`, `gateway/task.rs` `SEND_LINK_PREVIEWS` | live |
| Shared posts and reels as cards | **partly**: card opens a browser; no in-app playback; an encrypted one that only names its post is filled in from the server without saying who asks, not yet seen live | `LinkCard.java:10`, `web_connector/cards.rs`, `web_connector/stickers.rs` | live |
| Group event lines (renamed, added, theme) | **partly**: in encrypted groups people, names and admins, not theme, picture or nicknames; the server sends this session nothing for a theme or quick reaction in an encrypted chat | `NativeInboxAdapter.java:953`, `e2ee_group_lines.rs` | live, facts |
| Photo, video and sticker previews inline | **yes**: encrypted videos with their length | `ChatMedia.java`, `MediaFacts.java` | live |
| GIFs animate inline | **yes**: only while on screen | `ChatMotion.java`, `ChatClips.java` | live |
| Voice messages | **yes**: in the bubble, with place, drag and speed; the bars are the sound's own where the message states them, and ours do since December 25 | `VoiceBubble.java`, `VoicePlayer.java` | live |
| Voice message transcription | **no** | ref “Transcribe” | outside |
| Files received | **yes**: a card with name and size; up to 100 MB; over 8 MB from a private file | `MediaTransfer.java` | live |
| View-once photos and videos | **partly**: encrypted chats; sending seen live (Messenger shows "View photo"), opening a received one tested offline only, up to 32 MiB; none in plain chats | `ViewOnceScreen.java`, `e2ee_connector.rs` | live |
| Received location and live location | **partly**: a card with “Open in maps”, in plain chats only when the address is in the one known form; a pinned one from Messenger seen live December 25 in an encrypted chat; no map picture, and a live one is not followed | `ReadableCard.java`, `inbox_readable.rs`, `incoming.rs` | live, facts |
| Received contact card | **partly**: one of the two forms in encrypted chats, with call, email and Add to contacts; the other keeps a line | `ReadableContent.java`, `readable.rs` | live, facts |
| Several photos sent together shown as one | **yes**, in encrypted chats, both ways: each photo is a message whose metadata names its set (`groupID` 13, `groupSize` 14, `groupIndex` 15). Two or three are cards stepping from side to side; four or more are a pile whose tap opens a page of them all. Photos sent separately stay apart. A set saved before its name was kept is told by its near-equal time stamps | `PhotoRuns.java`, `PhotoGridRow.java`, `PhotoSetPage.java`, `inbox_extras.rs` | live, against Messenger |
| Disappearing messages honoured | **partly**: encrypted chats; only timers learned from received messages | `NativeInboxView.java:2320` | live |
| Turn disappearing messages on or off † | **partly**: encrypted one-to-one chats, off or 24 hours | `ChatManager.java`, `e2ee_message/encode.rs` | facts |
| Vanish mode † | **no** | ref “Vanish Mode” | facts |
| Translate a message | **no** | ref “Translate” | outside |

## Composer and sending

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Send text | **yes**: behind “Allow sending” | `NativeSendBar.java:225` | live, owner |
| Drafts kept per chat | **yes** | `NativeSendBar.java:784` | — |
| Quick reaction button on an empty box | **yes** | `NativeSendBar.java:648` | live |
| Hold the quick reaction to send it larger † | **partly**: sent in plain chats; a received one is drawn larger from an inferred position (R56), not yet seen on a device | `HoldToSize.java`, `gateway/task.rs` | live, facts |
| @mentions in groups, with “everyone” | **yes** | `Mentions.java:17` | live |
| Emoji picker with search, recents, skin tones | **yes** | `EmojiGrid.java`, `MediaSearch.java` | live |
| Recent and favorite stickers | **yes** | `StickerTray.java:106` | live |
| Sticker store and sticker search | **partly**: plain and encrypted chats, the account's packs, one page of search | `StickerShelf.java:218` | live, facts |
| Avatar stickers | **no** | ref “Open Avatar Sticker tray” | outside |
| GIF search | **yes**: search and trending; a picked GIF was sent live in the encrypted chat with yourself (December 25), not yet in a plain chat | `GifPicker.java`, `web_session/gif_search.rs` | live |
| Send a GIF file | **yes**: MP4 in encrypted chats | `GifTranscoder.java:27` | live |
| GIF, sticker or image from the keyboard or clipboard | **yes** | `PictureInput.java` | live |
| Send a photo or video from the gallery | **yes**: up to 10 at once; photos over 8 MB, and videos over the chat's limit or in another format, are made smaller on the phone | `AttachChoices.java:39`, `VideoMaker.java` | live |
| Write without a connection, and send again after a lost one | **yes** for texts, photos, videos, files and voice messages: they show "Waiting for network", go in their order over the next connection (texts also after the app was closed, for a day), and keep one ID, so a repeat stands in the chat once; what still fails is tapped to retry or delete. Stickers, reactions, edits, replies from a notification and forwards still need a connection | `NativeSendFlow.java`, `LaterSends.java`, `Client::name_next` | encrypted live (December 26, also with the answers cut off), plain offline only |
| Send several at once from the composer | **yes**: up to 10, each its own message; they wait above the message box and take its text along | `HeldRow.java`, `SendQueue.java` | live |
| Photo grid inside the attachment sheet † | **yes** | `RecentMedia.java` | live |
| HD photo toggle | **yes** for eligible still photos, one by one in the full view. Recipient display is unverified. | `PhotoQuality.java`, `SendPreview.java`, ref “HD quality” | live |
| Large files (Meta says up to 100 MB) | **yes**: 100 MB in encrypted chats, 25 MB in plain ones: picked, several at once, recorded, shared in and forwarded | `LargeAttachment.java`, `LargePick.java`, `SendQueue.java` | live |
| Take a photo or record video | **yes**: through the camera app | `AttachChoices.java:51` | live |
| In-app camera with effects and drawing | **no** | ref “Face and hand effects” | outside |
| Edit a photo before sending (crop, draw, text) † | **yes**: crop, turn, draw, text and undo, for one still photo | `PhotoEditor.java`, `PhotoEdit.java` | live |
| Record a voice message | **yes**: tap, or hold and review before sending | `HoldToRecord.java` | live |
| Caption on an attachment | **yes** | `ForwardSheet.java:104` | live |
| Share current or live location | **partly**: the current one, in encrypted chats; no live one and no map picture | `LocationShare.java`, `e2ee_connector.rs` | live, facts |
| Share a contact | **yes**: into plain chats | `PeopleScreen.java`, `gateway/share_contact.rs` | facts |
| Create a poll | **partly**: plain groups | `ChatDetails.java:134` | live, facts |
| Vote in a poll, see voters | **partly**: plain groups, with adding an option; encrypted group polls that came with their key show counts and voters (unverified live), with no voting | `PollCard.java`, `ReadableCard.java` | live, facts |
| Create an event or reminder | **partly**: a private reminder on a message, kept on this phone; no shared event | `ReminderPicker.java`, `ReminderReceiver.java`, ref “Create event” | facts |
| Schedule a message | **no** | ref “Schedule message” | facts |
| Send silently † | **no** | ref “Silent” | facts |
| Word effects and message effects † | **no** | ref “You set %s as the word effect for %s.” | facts |
| Payments | **no** | ref “PIN protection to secure payments” | outside |
| Meta AI in chats and composer | **no** | ref “Meta AI does not support transcription for this language at this time.” | outside |

## Message actions

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Long press: overlay with quick reactions and actions | **yes** | `MessageOverlay.java:68` | — |
| React with any emoji and take it back | **yes** | `MessageOverlay.java:205` | live |
| Double tap to react † | **yes** | `DoubleTap.java` | live |
| See who reacted | **yes**: from saved data | `ReactionSheet.java:73` | — |
| Reply with a quote | **yes**: a photo, video or sticker that is answered shows itself, small, behind the reply and beside the line over the box; where it cannot be loaded it is named | `MessageActions.java`, `QuotedPicture.java` | live |
| Copy text | **yes** | `MessageActions.java:16` | — |
| Forward to several chats | **yes**: one Send per chat | `ForwardSheet.java:50` | live |
| Reply with a photo, video, file, voice message, GIF, sticker or place | **yes** | `NativeSendBar.java` `answered`, `encode_media_reply` | photo in an encrypted chat live, the rest offline only |
| Say that a sent message was forwarded | **yes**: encrypted chats by a mark on the copy; plain to plain by the message's ID, which the server copies | `ForwardFlow.java`, `Action::Forward` | encrypted live, plain offline only |
| Edit your message | **yes** | `MessageActions.java:16` | live |
| See earlier versions of an edited message † | **yes**: the texts this phone had before each edit, and in plain chats those Messenger sends (not yet seen live), at most ten | `inbox_readable.rs`, `WebChatTools.java` | live |
| Unsend for everyone | **yes** | `MessageOverlay.java:68` | live |
| Remove for you | **yes**: in encrypted chats our other devices are told | `MessageActions.java:18`, `web_connector/removals.rs` | live |
| Pin a message and list pins | **yes** | `MessageActions.java:17`, `PinnedMessagesScreen.java:22` | live, facts |
| Share a message out to other apps | **yes** | `MessageActions.java:17` | — |
| Bump a message † | **partly**: encrypted chats, under More on a held message; seen live December 25, also in Messenger; none in plain chats | `MessageActions.java`, `e2ee_connector.rs` | live |
| Report a message | **no** | ref “Report” | facts |

## Photo and video viewer

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Full screen with zoom and swipe between a chat's media | **yes** | `MediaViewer.java:43` | — |
| Video play, pause and seek | **yes**: starts from its first parts while the rest comes, each part of an encrypted one checked; one sent from here can be played so in Messenger too | `ChatPlayer.java`, `MediaPieces.java`, `media/stream.rs` | — |
| Save to gallery, save a copy | **yes**: gallery save from Android 10 | `MediaViewer.java:266` | — |
| Share and forward from the viewer | **yes** | `MediaViewer.java:270` | — |
| Reply or react from the viewer † | **yes** | `MediaViewer.java`, `ViewerAnswer.java` | live |
| Auto-save received photos | **yes**: off by default; Android 10 and later; never a disappearing photo | `PhotoSaver.java`, `inbox_autosave.rs` | live |
| Shared albums in groups | **no** | ref “View album” | facts |

## Chat details

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Details screen with call, mute and search buttons | **yes** | `ChatDetailsScreen.java:25` | — |
| View a person's profile | **yes**: a page from what is saved here; the public profile opens in the browser | `PersonPage.java`, `PersonScreen.java` | — |
| Search in the conversation | **yes**: words in any order, with or without accents; older messages from the server in plain chats, encrypted ones as far as they are saved | `inbox_match.rs`, `ServerSearch.java` | live |
| Change theme for everyone | **yes**: seen working in an encrypted chat on December 24 | `ChatManager.java:361` | live in plain chats |
| Theme backgrounds, gradients, header, system bars and message box, in light and dark | **yes** | `ThemeScreen.java:103` | live |
| Chat color on this device only | **yes** | `WebChatTools.java:766` | — |
| Change quick reaction | **yes**: Messenger took it in an encrypted chat on December 24 | `ChatDetails.java:123` | live in plain chats |
| Nicknames | **yes** | `ChatDetails.java:125` | live, facts |
| Media, files and links | **partly**: saved ones, and in plain chats older ones asked of the server while you scroll; not seen working live | `SharedMediaScreen.java`, `web_connector/shared_media.rs` | live |
| Pinned messages row | **yes** | `ChatDetails.java` | live |
| Create a group with this person † | **yes**: from the chat's details | `ChatDetails.java` | live |
| Read receipts for this chat only | **yes**: on this device | `inbox_receipts_off.rs`, `activity.rs` | live |
| Verify end-to-end encryption keys | **yes**: compare keys by eye; no automatic check | `CompareKeysScreen.java`, `compare_keys.rs` | — |
| Delete chat | **yes**: in encrypted chats on this device, and our other devices are told | `ChatManageFlow.java`, `inbox_sealed.rs` | live |

## Groups

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Member list | **yes** | `ChatManager.java:443` | live |
| Add and remove people | **yes**: encrypted groups may refuse an add | `ChatManager.java:448` | live |
| Group name | **yes** | `ChatDetails.java:131` | live |
| Group photo | **yes** | `ChatDetails.java:133` | live |
| Leave group | **yes** | `ChatDetails.java:191` | live |
| Make or remove admins | **partly**: plain groups; roles show once the server resends them | `ChatManager.java`, `gateway/admin.rs` | live, facts |
| Approve people who ask to join | **partly**: an admin sees and switches the setting; no list of requests | `ChatDetails.java`, `gateway/admin.rs` | live, facts |
| Invite link and QR code for a group | **partly**: shown, copied, shared and drawn as a code; a link joins its group after a question; an admin can reset it (task 427, not tried live); not created | `InviteLink.java`, `JoinFlow.java`, `QrCode.java` | live, facts |
| Send messages in encrypted groups | **yes**: tried only on synthetic data | `NativeSendBar.java:33` | live |
| Mute @mention and reply notifications separately † | **yes**: a muted group can still tell of them; not of @everyone | `NotificationPlanner.java`, `inbox_notify.rs` | live |
| Communities and channels | **no** | ref “Suggested channel” | facts, owner |

## Calls

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Voice or video call a person | **partly**: confirms, then opens Meta's Messenger | `NativeInboxView.java:315` | outside |
| Group calls, rooms, screen sharing | **no**: handed to Meta's app only | `CallHandoff.java:95`, ref “Screen sharing” | outside |
| Incoming call rings | **partly**: encrypted calls only; answer in Meta's app | `MessageNotifier.java:92` | facts, live |
| Missed call notice | **partly**: encrypted calls only | `MessageNotifier.java:153` | facts, live |
| Call history lines and calls tab | **partly**: plain chats show server event lines; no tab | `NativeInboxAdapter.java:953`, ref “Missed call” | facts |

## Notifications

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| New message notifications, one per chat | **yes**: while the sync service stays connected | `MessageNotifier.java:52` | live |
| Push when the app is stopped | **no**: needs the foreground connection | `MessengerSyncService.java:31` | facts, owner |
| Reply from the notification | **yes** | `MessageNotifier.java:560` | live |
| Mark as read from the notification | **yes** | `MessageNotifier.java:572` | live |
| React with a like from the notification † | **yes**: the 👍 is sent as a reply only where no reaction can be | `ReplyOutbox.java` | live |
| Bubbles / chat heads | **yes**: Android bubbles from version 11; no floating heads before that | `BubbleActivity.java` | live |
| Mute a chat for a time | **yes**: this device or the account | `ChatAlerts.java:12`, `ChatManager.java:386` | live |
| Hide names and text | **yes** | `SettingsRows.java:101` | — |
| Sounds and vibration | **yes**: through Android's notification settings | `SettingsRows.java:98` | — |
| Reaction notifications † | **yes**: silent, none for old reactions | `ReactionNews.java`, `inbox_reaction_news.rs` | live |

## Settings, privacy and safety

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Dark mode | **yes** | `SettingsScreen.java:119` | — |
| Transitions between pages, tabs, sheets and for a new message | **yes**: chats fade, details slide, as seen in Messenger 589; the rest is our own | `PageMotion.java:22` | live |
| Turn Active Status on or off, appear offline | **partly**: the account's own setting is read live (December 24) and can be changed with Allow sending on (turned on live December 26) | `ActiveStatus.java`, `web_session/active_status.rs` | live |
| Turn read receipts and typing off | **yes** | `SettingsRows.java:106` | live |
| Block and unblock | **yes**: from a chat | `ChatDetails.java:189` | live |
| List of blocked people | **partly**: people this app has seen, and a link to Facebook's own list when Messenger's cannot be read (the web endpoint answered our query with errors on December 24; the web client has no list either, R70) | `PeopleScreen.java` | facts |
| Restrict or ignore a person | **yes**: restrict and unrestrict from details, the long press menu and Settings; restrictions made elsewhere are not seen | `inbox_restrictions.rs`, `ChatManageFlow.java` | live |
| Report a person or chat, report a problem | **no** | ref “Report a problem” | facts |
| Who can message you (delivery settings) † | **partly**: a row that opens Facebook's settings, as the web client does | `SettingsRows.java` | outside |
| Secure storage and chat restore | **partly**: restore with the PIN works, with photos and stickers (seen live December 25); this app does not turn storage on, change the PIN or use a 40-character code | `RestoreScreen.java`, `web_connector/restore.rs` | owner, live |
| App lock | **yes** | `AppLock.java`, `LockGate.java` | — |
| Data saver | **yes**: on metered networks pictures load on a tap | `DataSaver.java` | live |
| Language choice | **partly**: English text only; logged-out language sheet | `MainActivity.java:87` | owner |
| Name and profile picture shown in Settings | **yes** | `SettingsScreen.java:19` | — |
| Your QR code and message link | **yes**: made from the saved username or account number | `OwnLink.java` | facts |
| Change name, photo or avatar † | **no** | ref “Create avatar audio message” | facts |

## Account and system

| Feature | State here | Proof | Needs |
| --- | --- | --- | --- |
| Sign in, including checkpoints | **yes**: Facebook's own web page | `WebSessionLoginActivity.java:40` | — |
| Create account and recover password | **partly**: screens stop at an offline boundary | `MainActivity.java:607` | owner |
| Switch between accounts | **no** | ref “Switch accounts” | owner |
| Log out | **yes** | `SettingsRows.java:115` | — |
| Upload or sync phone contacts | **no** | ref “Upload contacts” | facts, owner |
| Share into the app from other apps | **yes** | `ShareActivity.java:23` | live |
| Chat shortcuts and direct share targets | **yes** | `ChatShortcuts.java:30` | — |
| Open m.me and fb-messenger links | **partly**: a saved chat by its number, or by a username one saved contact has; else the browser | `IncomingLink.java`, `LinkActivity.java` | live |
| Reconnect after restart | **yes** | `AndroidManifest.xml:9` | — |
| Marketplace and business chats, ads, shops | **no** | ref “Marketplace” | outside |
