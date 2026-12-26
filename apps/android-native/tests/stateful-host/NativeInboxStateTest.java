package org.messengpui.nativeapp;

import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

/** Real Java/JNI regression for edited, unsent, attachment and reacted messages. Synthetic data only. */
public final class NativeInboxStateTest {
    private static String said(NativeInbox.Reaction reaction, String owner) {
        return reaction.emoji + " " + reaction.who(owner);
    }

    private static int assertions;

    private NativeInboxStateTest() {}

    public static void main(String[] args) throws Exception {
        if (args.length != 2) throw new AssertionError("expected two fixture database paths");
        String database = new java.io.File(args[0]).getPath();
        String account = "7", thread = "state-thread";
        cards(new java.io.File(args[1]).getPath(), account);

        check(NativeInbox.stickerRefsNative(database,account,false,new String[0]).length==0,"non-sticker files are excluded");
        check(NativeInbox.stickerRefsNative(database,account,true,new String[]{"other","p1"}).length==0,"favorite must still be a sticker");
        check(NativeWebSession.knownStickerNative(0,"source","mid")==0,"no catalog hint without a session");
        for (String[] malformed : new String[][]{null,{null,"id"},{"t",""},{"t"},new String[50]})
            check(NativeInbox.stickerRefsNative(database,account,true,malformed)==null,"invalid sticker references refused");
        check("Team".equals(NativeInbox.chatHeadingNative(database,account,thread)), "explicitly named header");
        check("Ada".equals(NativeInbox.chatHeadingNative(database,account,"other")), "header derives the private contact name");
        check("unknown".equals(NativeInbox.chatHeadingNative(database,account,"unknown")), "missing heading falls back to ID");
        check(NativeInbox.chatHeadingNative(database,"99",thread)==null, "never expose another account's heading");
        NativeInbox.Page oranges = await(NativeInbox.searchMessages(database, account, "oranges", null, 10));
        check(oranges.messages.size() > 0 && "Team".equals(oranges.messages.get(0).chat), "a match names its chat");
        check(NativeWebSession.routeRevisionNative(0, thread) < 0, "no route watch on a stopped session");
        check(NativeWebSession.quickEmojiNative(0,thread)==null,"no chat emoji on a stopped session");
        check(NativeWebSession.avatarVersionNative(0, thread) == 0, "no picture stamp on a stopped session");
        NativeInbox.Page chats = await(NativeInbox.readThreadMetas(database, account, null, 1));
        check(chats.isSuccess() && chats.messages.size() == 1 && chats.nextCursor != null, "chat list pages");
        NativeInbox.Message top = chats.messages.get(0);
        check(thread.equals(top.id) && thread.equals(top.threadId) && top.encrypted && top.hasMessages
                && top.unread == 2 && "Team".equals(top.title) && top.timestampMs == 5000, "stable thread and metadata");
        check("m4".equals(top.firstUnread), "the older of two unread messages is the voice note");
        check("8".equals(top.senderId) && "Ada".equals(top.senderName) && "synthetic plain".equals(top.body),
                "most recent author and text");
        NativeInbox.Page more = await(NativeInbox.readThreadMetas(database, account, chats.nextCursor, 1));
        check(more.messages.size() == 1 && more.nextCursor != null && "other".equals(more.messages.get(0).threadId)
                && "7".equals(more.messages.get(0).senderId) && "📷 Photo\nsynthetic lake".equals(more.messages.get(0).display()),
                "attachment preview and author survive JNI");
        check(!await(NativeInbox.readThreadMetas(database, "99", null, 1)).isSuccess(), "no cross-account preview");

        // Nothing in this fixture left the inbox, so each folder list reads empty.
        for (int list = 1; list <= 3; list++) {
            NativeInbox.Page folder = await(NativeInbox.readThreadList(database, account, list, null, 20));
            check(folder.isSuccess() && folder.messages.isEmpty() && folder.nextCursor == null, "empty folder list");
            check(!await(NativeInbox.readThreadList(database, account, list, chats.nextCursor, 1)).isSuccess(),
                    "a chat list cursor cannot be used in a folder list");
        }
        check(!await(NativeInbox.readThreadList(database, "99", 1, null, 20)).isSuccess(), "no cross-account folder");
        // The unread list and this device's marks, through the real native reader.
        check("p1".equals(NativeWebSession.markUnreadNative(database, account, "other", true)), "marked, newest named");
        NativeInbox.Page unread = await(NativeInbox.readThreadList(database, account, 4, null, 20));
        check(unread.isSuccess() && unread.messages.size() == 2 && thread.equals(unread.messages.get(0).threadId)
                && !unread.messages.get(0).marked && unread.messages.get(0).unread == 2
                && "other".equals(unread.messages.get(1).threadId) && unread.messages.get(1).marked
                && unread.messages.get(1).unread == 0 && unread.messages.get(1).firstUnread == null,
                "a count and a mark both list a chat, only a count gives a starting message");
        check(NativeWebSession.openedNative(database, account, "other")
                && !NativeWebSession.openedNative(database, account, "other"), "opening removes the mark once");
        check(await(NativeInbox.readThreadList(database, account, 4, null, 20)).messages.size() == 1, "mark gone");
        check(NativeWebSession.markUnreadNative(database, "99", "other", true) == null, "no mark for another account");
        // Past the Java facade, the native side checks the folder itself.
        java.lang.reflect.Method raw = NativeInbox.class.getDeclaredMethod("readThreadListNative",
                String.class, String.class, int.class, String.class, int.class);
        raw.setAccessible(true);
        for (int list : new int[]{Integer.MIN_VALUE, -1, 0, 5, Integer.MAX_VALUE}) {
            check(await(NativeInbox.readThreadList(database, account, list, null, 1)).error
                    == NativeInbox.Error.INVALID_REQUEST, "unknown folder refused in Java");
            NativeInbox.Page refused = (NativeInbox.Page) raw.invoke(null, database, account, list, null, 1);
            check(refused.error == NativeInbox.Error.INVALID_REQUEST && refused.messages.isEmpty(),
                    "unknown folder refused by the native reader");
        }
        check(((NativeInbox.Page) raw.invoke(null, database, account, 1, null, 0)).error
                == NativeInbox.Error.INVALID_REQUEST, "page size checked for a folder list");

        NativeInbox.Page lake = await(NativeInbox.searchChats(database, account, " LAKE ", null, 1));
        check(lake.isSuccess() && lake.messages.size()==1 && "other".equals(lake.messages.get(0).threadId)
                && lake.nextCursor==null, "one matching chat beyond the first unfiltered page");
        NativeInbox.Page names = await(NativeInbox.searchChats(database, account, "AdA", null, 1));
        check(names.isSuccess() && names.messages.size()==1 && "Team".equals(names.messages.get(0).title)
                && names.nextCursor!=null, "search named chat members");
        NativeInbox.Page rest = await(NativeInbox.searchChats(database, account, "AdA", names.nextCursor, 1));
        check(rest.isSuccess() && "other".equals(rest.messages.get(0).id) && rest.nextCursor==null, "page matching chats");
        check(!await(NativeInbox.searchChats(database, account, "ada", names.nextCursor, 1)).isSuccess(),
                "query-scoped cursor");
        check(!await(NativeInbox.searchChats(database, account, "AdA", chats.nextCursor, 1)).isSuccess(),
                "list cursor cannot be used in chat search");
        check(!await(NativeInbox.readThreadMetas(database, account, names.nextCursor, 1)).isSuccess(),
                "search cursor cannot be used in chat list");
        check(!await(NativeInbox.searchChats(database, "99", "lake", null, 1)).isSuccess(), "no cross-account search");
        for (String value : new String[]{null, "", " \u00a0", "\ud800", new String(new char[513]).replace('\0','x')}) {
            check(await(NativeInbox.searchChats(database, account, value, null, 1)).error==NativeInbox.Error.INVALID_REQUEST,
                    "invalid search input");
        }

        NativeInbox.Page own = await(NativeInbox.readHistory(database, account, "other", null, 20));
        check(own.isSuccess() && own.messages.get(0).seen && !top.seen, "peer receipt on history only");
        NativeInbox.Message looked = own.messages.get(0);
        check(looked.delivered && looked.moreReaders == 0 && !top.delivered && top.readers == null
                && java.util.Arrays.equals(looked.readers, new String[]{"8", "Ada"}), "the reader through JNI");

        NativeInbox.Page group = await(NativeInbox.readHistory(database, account, "group", null, 20));
        check(group.isSuccess() && "Seen by Morgan and Sam".equals(group.messages.get(0).seenBy)
                && group.messages.get(0).seen && group.messages.get(0).delivered && own.messages.get(0).seenBy == null,
                "group readers through JNI");
        String[] both = group.messages.get(0).readers;
        check(both.length == 4 && java.util.Arrays.asList(both).containsAll(
                java.util.Arrays.asList("9", "Morgan", "10", "Sam")), "who to picture under it");
        NativeInbox.Page held = await(NativeInbox.readHistory(new java.io.File(args[1]).getPath(), account, "held", null, 20));
        // Newest first: words, then the sizes 3, 2 and 1, then the usual size.
        check(held.isSuccess() && held.messages.size() == 5 && held.messages.get(0).hotEmoji == 0
                && held.messages.get(1).hotEmoji == 3 && held.messages.get(2).hotEmoji == 2 && held.messages.get(3).hotEmoji == 1
                && held.messages.get(4).hotEmoji == 0 && held.messages.get(2).with(null, null).hotEmoji == 2,
                "a held quick reaction's size through JNI");
        NativeInbox.Message words = held.messages.get(0), usual = held.messages.get(4);
        check(words.forwarded && "Replied to a synthetic story".equals(words.replyLine) && words.reply.id.isEmpty()
                && "synthetic story".equals(words.reply.excerpt) && !usual.forwarded && usual.replyLine == null,
                "where a message came from through JNI");
        NativeInbox.Page states = await(NativeInbox.readHistory(new java.io.File(args[1]).getPath(), account, "look", null, 20));
        // Newest first: k19, k18, k17, k16.
        NativeInbox.Message sent = states.messages.get(0), arrived = states.messages.get(1),
                one = states.messages.get(2), several = states.messages.get(3);
        check(sent.id.equals("k19") && !sent.delivered && !sent.seen && sent.readers == null, "only sent");
        check(arrived.id.equals("k18") && arrived.delivered && !arrived.seen && arrived.readers == null, "delivered");
        check(one.id.equals("k17") && one.seen && one.readers.length == 2 && one.readers[1].equals("Kim")
                && one.moreReaders == 0, "seen by one");
        check(several.id.equals("k16") && several.seen && several.readers.length == 6 && several.moreReaders == 1
                && several.seenBy.startsWith("Seen by "), "seen by several, the rest counted");

        NativeInbox.Page history = await(NativeInbox.readHistory(database, account, thread, null, 20));
        check(history.isSuccess() && history.messages.size() == 5, "history reads");
        // Newest first: m5, m4, m3, m2, m1.
        NativeInbox.Message plain = history.messages.get(0), voice = history.messages.get(1), photo = history.messages.get(2),
                unsent = history.messages.get(3), edited = history.messages.get(4);

        check(plain.id.equals("m5") && plain.display().equals("synthetic plain") && !plain.edited && !plain.unsent
                && plain.kind == NativeInbox.KIND_TEXT && plain.reactions == null, "an untouched message is plain text");
        check(plain.reply != null && plain.reply.id.equals("m1") && plain.reply.sender.equals("8")
                && plain.reply.excerpt.equals("synthetic oranges"), "quoted message resolves the edited text through JNI");
        check(voice.reply == null, "unsent original is never quoted");
        check(voice.kind == NativeInbox.KIND_VOICE && voice.display().equals("🎤 Voice message") && voice.body.isEmpty(),
                "a voice note has a placeholder");
        check(photo.kind == NativeInbox.KIND_IMAGE && photo.display().equals("📷 Photo\nsynthetic caption"),
                "a photo shows its caption under the placeholder");
        check("❤️ 2  😂 1".equals(photo.reactions), "reactions are counted and compact");
        check("😂".equals(photo.myReaction) && "😂".equals(photo.with(null,null).myReaction)
                && unsent.myReaction==null && plain.myReaction==null, "viewer reaction survives local projections");
        NativeInbox.Reaction[] people = NativeInbox.reactionPeopleNative(database, account, thread, photo.id, null, null);
        check(people.length==3 && said(people[0], account).equals("😂 You")
                && said(people[1], account).equals("❤️ Sam") && said(people[2], account).equals("❤️ Morgan"),
                "saved people with display names and viewer identity");
        check(NativeInbox.reactionPeopleNative(database,account,thread,photo.id,"7", null).length==1,"exclusive reaction boundary");
        check(NativeInbox.reactionPeopleNative(database,account,"other",photo.id,null, null).length==0,"no cross-thread reaction list");
        check(NativeInbox.reactionPeopleNative(database,account,thread,unsent.id,null, null).length==0,"unsent reactions stay hidden");
        check(NativeInbox.reactionPeopleNative(database,"99",thread,photo.id,null, null)==null,"wrong reaction owner refused");
        check(NativeInbox.reactionPeopleNative(database,account,thread,photo.id,"", null) == null,"empty reaction cursor refused");
        check(java.util.Arrays.asList("3", "❤️", "2", "😂", "1").equals(java.util.Arrays.asList(
                NativeInbox.reactionCountsNative(database, account, thread, photo.id))), "reaction counts through JNI");
        check(java.util.Arrays.asList("0").equals(java.util.Arrays.asList(
                NativeInbox.reactionCountsNative(database, account, thread, unsent.id)))
                && NativeInbox.reactionCountsNative(database, "99", thread, photo.id) == null, "no counts to give");
        check(NativeInbox.reactionPeopleNative(database, account, thread, photo.id, null, "❤️").length == 2,
                "people who chose one emoji");
        NativeInbox.Message[] pins = NativeInbox.pinsNative(database, account, "other");
        check(pins.length == 2 && pins[0].id.equals("not-saved") && pins[0].senderId.isEmpty()
                && pins[1].id.equals("p1") && pins[1].threadId.equals("other") && pins[1].senderId.equals(account)
                && pins[1].display().equals("📷 Photo\nsynthetic lake") && pins[1].timestampMs == 4000,
                "pins through JNI, latest pinned first");
        check(own.messages.get(0).pinned && own.messages.get(0).with(null, null).pinned && !plain.pinned,
                "a pinned row is marked in history");
        check(NativeInbox.pinsNative(database, account, thread).length == 0
                && NativeInbox.pinsNative(database, "99", "other") == null, "no pins for encryption or another account");
        check(unsent.unsent && unsent.display().equals("Message unsent") && unsent.body.isEmpty() && unsent.reactions == null,
                "an unsent message keeps its place, loses its text and shows no reactions");
        check(edited.edited && !edited.unsent && edited.display().equals("synthetic oranges")
                && edited.body.equals("synthetic oranges") && edited.reactions == null, "an edit shows the new text, marked edited");

        // The same details come with search results and a page that starts at one message.
        NativeInbox.Page found = await(NativeInbox.searchMessages(database, account, "oranges", null, 10));
        check(found.isSuccess() && found.messages.size() == 1 && found.messages.get(0).edited, "search finds the new text");
        check(await(NativeInbox.searchMessages(database, account, "apples", null, 10)).messages.isEmpty(), "not the old text");
        check(await(NativeInbox.searchMessages(database, account, "secret", null, 10)).messages.isEmpty(), "not an unsent text");
        NativeInbox.Page from = await(NativeInbox.readFromMessage(database, account, thread, "m3", 10));
        check(from.isSuccess() && from.messages.get(0).id.equals("m3") && "❤️ 2  😂 1".equals(from.messages.get(0).reactions),
                "a page from one message carries reactions");

        // A reply quotes what is shown, never an empty string.
        check(NativeInboxCompose.Reply.from(unsent).excerpt.equals("Message unsent"), "an unsent message quotes its notice");
        // A synthetic, absent handle exercises all signatures without opening a session.
        check(NativeWebSession.catalogStickerNative(0,"source","id")==0 &&
                NativeWebSession.sendStickerNative(0,"thread","source","id",123,null)==0,"catalog lookups require a real session");
        check(NativeWebSession.stickerNative(0,"source","id")==null, "absent session cannot access sticker bytes");
        check(NativeWebSession.plainPreviewNative(0,"source","id",1)==null,"absent session cannot fetch previews");
        check(NativeWebSession.mediaStampNative(0,"source","id")==0,"absent session has no attachment count");
        check(NativeWebSession.mediaPartsNative(0,"source","id")==null,"absent session has no file list");
        check(NativeWebSession.mediaPartNative(0,"source","id",1)==null,"absent session cannot open a part");
        check(!NativeWebSession.gifNative(0,"source","id"), "absent session never marks a video as a GIF");
        NativeWebSession.setActivityNative(0,false);
        NativeWebSession.viewedNative(0,"other","p1");
        NativeWebSession.composingNative(0,"other",NativeWebSession.SEND_PLAIN,true);
        check(NativeWebSession.typingNative(0,"other") == null && NativeWebSession.typingThreadsNative(0) == null,
                "absent session has no typing activity");
        for (int kind : new int[]{NativeWebSession.SEND_PLAIN, NativeWebSession.SEND_ENCRYPTED}) {
            check(NativeWebSession.sendMediaNative(0,kind,"other","a.png","image/png",new byte[]{0},false,false,false,0,0,new byte[0],"snow 🎿",false,false,null,null)==0,
                    "absent session refuses media");
            check(NativeWebSession.editNative(0,kind,"other","p1","test")==0, "absent session refuses edits");
            check(NativeWebSession.unsendNative(0,kind,"other","p1")==0, "absent session refuses unsends");
            check(NativeWebSession.reactNative(0,kind,"other","p1","")==0, "absent session refuses reactions");
            check(NativeWebSession.replyNative(0,kind,"other","p1","test")==0, "absent session refuses replies");
        }
        org.json.JSONArray notices = new org.json.JSONObject(
                NativeNotify.incomingNative(database,account,0,"",account,20)).getJSONArray("messages");
        org.json.JSONArray active = new org.json.JSONObject(
                NativeNotify.activeNative(database,account,new String[]{"m4","p1","m1","m2","missing"})).getJSONArray("messages");
        check(active.length()==2 && active.getJSONObject(0).getString("id").equals("m4")
                && active.getJSONObject(1).getString("body").equals("synthetic oranges"),
                "recheck removes outgoing, withdrawn and missing messages and uses the edited text");
        for (String[] invalidIds : new String[][]{null, new String[0], new String[51], {null}, {""}, {"bad\nid"}, {"\ud800"}}) {
            check(!new org.json.JSONObject(NativeNotify.activeNative(database,account,invalidIds)).getBoolean("ok"),
                    "malformed recheck request rejected");
        }
        String[] maximum = new String[50];
        java.util.Arrays.fill(maximum,"m1");
        check(new org.json.JSONObject(NativeNotify.activeNative(database,account,maximum)).getJSONArray("messages").length()==50,
                "maximum-size batch");
        check(!new org.json.JSONObject(NativeNotify.activeNative(database,"99",maximum)).getBoolean("ok"),
                "wrong account cannot refresh a notice");
        String[] ids = new String[]{"m4","p1","m1","m2","missing"};
        org.json.JSONObject snapshot = new org.json.JSONObject(NativeNotify.snapshotNative(database,account,ids,0,3001,20,true));
        org.json.JSONArray visible = snapshot.getJSONArray("active");
        check(visible.length()==2 && visible.getJSONObject(0).getString("id").equals("m4")
                && visible.getJSONObject(1).getString("body").equals("synthetic oranges"),"one snapshot rechecks active rows");
        check(snapshot.getJSONArray("messages").length()==2
                && snapshot.getJSONArray("messages").getJSONObject(0).getString("id").equals("m5"), "new arrivals use the same snapshot, in the order they came");
        String privateReply = NativeNotify.snapshotNative(database,account,ids,0,0,20,false);
        org.json.JSONObject hidden = new org.json.JSONObject(privateReply);
        check(hidden.getJSONArray("active").length()==2 && hidden.getJSONArray("messages").length()==4, "hidden mode preserves identity and order");
        for (String key : new String[]{"body","kind","title","sender_name","Team","Ada","synthetic"})
            check(!privateReply.contains(key), "private mode omits all content and names");
        String[] all = new String[264];
        java.util.Arrays.fill(all,"m5");
        check(new org.json.JSONObject(NativeNotify.snapshotNative(database,account,all,0,0,20,true))
                .getJSONArray("active").length()==264,"all posted lines with bounded JNI references");
        for (String[] bad : new String[][]{null,new String[265],{""},{null},{"bad\nid"}})
            check(!new org.json.JSONObject(NativeNotify.snapshotNative(database,account,bad,0,0,1,true)).getBoolean("ok"),"invalid active notice");
        check(!new org.json.JSONObject(NativeNotify.snapshotNative(database,"99",ids,0,0,1,true)).getBoolean("ok"), "wrong snapshot owner");
        check(notices.length()==4 && notices.getJSONObject(0).getString("id").equals("m1")
                && notices.getJSONObject(1).getString("id").equals("m3"), "skip unsent and own notifications");
        check(notices.getJSONObject(1).getInt("kind")==NativeInbox.KIND_IMAGE
                && notices.getJSONObject(2).getInt("kind")==NativeInbox.KIND_VOICE, "attachment kinds reach the planner");
        check(!new org.json.JSONObject(NativeNotify.incomingNative(database,"8",0,"","8",20)).getBoolean("ok"),
                "wrong notification account rejected");
        check(new org.json.JSONObject(NativeCalls.targetNative(database, account, "other")).getString("peer").equals("8"),
                "calls resolve plain one-to-one");
        check(new org.json.JSONObject(NativeCalls.targetNative(database, account, "missing")).isNull("peer"),
                "an unresolved call target stays unset");
        check(!NativeWebSession.viewedLocallyNative(database, "99", thread, "m5")
                && !NativeWebSession.viewedLocallyNative(database, account, thread, "m4")
                && !NativeWebSession.viewedLocallyNative(database, account, "other", "m5"),
                "offline reads require the right owner, chat and current head");
        MessengerSyncState.Snapshot offline = new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                11, account, "{\"phase\":\"failed\",\"error\":\"http\"}", false);
        MessengerSyncState.Snapshot rejected = new MessengerSyncState.Snapshot(MessengerSyncState.Phase.RUNNING,
                11, account, "{\"phase\":\"failed\",\"permanent\":true}", false);
        NativeWebSession.viewed(database, account, thread, "m5", rejected);
        MessengerSyncState.signingOut = true;
        try { NativeWebSession.viewed(database, account, thread, "m5", offline); }
        finally { MessengerSyncState.signingOut = false; }
        check(await(NativeInbox.readThreadList(database, account, 4, null, 20)).messages.size() == 1,
                "neither a rejected session nor sign-out changes unread counts");
        NativeWebSession.viewed(database, account, thread, "m5", offline);
        check(await(NativeInbox.readThreadList(database, account, 4, null, 20)).messages.isEmpty()
                && await(NativeInbox.readThreadMetas(database, account, null, 1)).messages.get(0).unread == 0
                && await(NativeInbox.readThreadMetas(database, account, null, 1)).messages.get(0).firstUnread == null
                && !NativeWebSession.viewedLocallyNative(database, account, thread, "m5"),
                "one visible head clears the offline badge once, with no connection");
        check(new org.json.JSONObject(NativeNotify.activeNative(database, account, ids))
                .getJSONArray("messages").length() == 0, "an offline read retires this chat’s earlier notices");
        String root = new java.io.File(database).getParent();
        byte[] key = new byte[32], wrong = new byte[32];
        wrong[0] = 1;
        String body = "🍎\n  synthetic reply\u0000end";
        int route = NativeWebSession.SEND_ENCRYPTED;
        check(NativeWebSession.draftNative(root, account, key, route, thread, body, "m1", null).length == 0, "draft saved");
        check(await(NativeInbox.searchChats(database, account,"synthetic reply",null,10)).messages.isEmpty(),
                "chat search never reads drafts");
        check(body.equals(NativeWebSession.draftPreviewNative(root,account,key,route,thread)), "exact saved draft preview");
        check(NativeWebSession.draftPreviewNative(root,account,wrong,route,thread)==null, "wrong key hides preview");
        check(NativeWebSession.draftNative(root,account,key,1,thread,"wrong route",null, null)!=null
                && NativeWebSession.draftPreviewNative(root,account,key,1,thread)==null,
                "existing draft on old encryption route has no chat-list preview");
        NativeWebSession.draftNative(root,account,key,1,thread,"",null, null);
        String[] saved = NativeWebSession.draftNative(root, account, key, route, thread, null, null, null);
        check(saved.length == 4 && saved[3].isEmpty() && body.equals(saved[0]) && "m1".equals(saved[1]) && "synthetic oranges".equals(saved[2]),
                "exact text and current original on reopen");
        check(NativeWebSession.draftNative(root, account, wrong, route, thread, null, null, null) == null, "no wrong key");
        check(NativeWebSession.draftNative(root, account, key, route, thread, "\ud800", null, null) == null, "reject lone surrogate");
        check(NativeWebSession.draftNative(root, account, key, route, thread, null, null, null)[0].equals(body), "failed save preserved draft");
        check(NativeWebSession.draftNative(root, account, key, 1, thread, null, null, null)[0].isEmpty(), "route isolation");
        check(NativeWebSession.draftNative(root, "70", key, route, thread, null, null, null)[0].isEmpty(), "account isolation");
        for (NativeInbox.Message media : new NativeInbox.Message[]{photo,voice}) {
            check(NativeWebSession.draftNative(root,account,key,route,thread,"",media.id, null)!=null, "quote media");
            saved = NativeWebSession.draftNative(root,account,key,route,thread,null,null, null);
            check(NativeInboxCompose.Reply.from(media).excerpt.equals(saved[2]),"restored attachment quote matches new quote");
        }
        for (String id : new String[]{"m2", "p1", "missing"}) {
            check(NativeWebSession.draftNative(root, account, key, route, thread, "", id, null) != null, "quote-only save");
            saved = NativeWebSession.draftNative(root, account, key, route, thread, null, null, null);
            check(id.equals(saved[1]) && saved[2] == null, "no excerpt for wrong thread, removed or missing message");
            check("".equals(NativeWebSession.draftPreviewNative(root,account,key,route,thread)), "quote-only draft hides target");
        }
        String prefix = new String(new char[159]).replace('\0','x') + "🚲";
        check(NativeWebSession.draftNative(root,account,key,route,thread,prefix+"tail",null, null)!=null
                && (prefix+"…").equals(NativeWebSession.draftPreviewNative(root,account,key,route,thread)),
                "160 complete Unicode scalar values in a preview");
        check(NativeWebSession.draftNative(root, account, key, route, thread, "", null, null) != null, "erase");
        check(NativeWebSession.draftPreviewNative(root,account,key,route,thread)==null,"no preview after clear");
        saved = NativeWebSession.draftNative(root, account, key, route, thread, null, null, null);
        check(saved[0].isEmpty() && saved[1] == null && saved[2] == null, "no draft after erase");
        check(NativeWebSession.removalKindNative(database,account,thread) == NativeWebSession.REMOVE_DEVICE
                && NativeWebSession.removalKindNative(database,"99",thread)==0
                && NativeWebSession.removalKindNative(database,account,"absent")==0, "removal scope requires saved owner and chat");
        check(NativeWebSession.removeNative(0,"42","p1")==0, "no server removal without a session");
        check(NativeWebSession.removeSealedNative(0,database,"99",thread,"m1",true) == 0
                && NativeWebSession.removeSealedNative(0,database,account,"other","p1",true) == 0
                && NativeWebSession.removeSealedNative(0,database,account,thread,"m2",true) == 0
                && NativeWebSession.removeSealedNative(0,database,account,thread,"p1",true) == 0,
                "local removal refuses other accounts, plain messages, unsends and wrong threads");
        check(NativeWebSession.removeSealedNative(0,database,account,thread,"m1",true) == -1
                && NativeWebSession.removeSealedNative(0,database,account,thread,"m1",true) == 0, "local removal only applies once");
        NativeInbox.Page after = await(NativeInbox.readHistory(database,account,thread,null,20));
        check(after.isSuccess() && after.messages.size()==4 && after.messages.get(0).reply==null
                && await(NativeInbox.searchMessages(database,account,"oranges",null,10)).messages.isEmpty(),
                "history, quote and search forget a removed message");
        check(new org.json.JSONObject(NativeNotify.activeNative(database,account,new String[]{"m1"}))
                .getJSONArray("messages").length()==0, "local removal retires the alert");
        System.out.println("NativeInboxStateTest: " + assertions + " assertions passed");
    }

    /** A saved card reaches Java with its message, and so do its labels in the chat list. */
    private static void cards(String database, String account) throws Exception {
        NativeInbox.Page plain = await(NativeInbox.readHistory(database, account, "701", null, 20));
        check(plain.isSuccess() && plain.messages.size() == 1, "plain card chat");
        LinkCard link = plain.messages.get(0).card;
        check(link != null && !link.shared && "Synthetic article".equals(link.title)
                && "A synthetic description of an example page".equals(link.subtitle)
                && "https://example.org/article".equals(link.url) && "example.org".equals(link.host)
                && link.count == 1 && !link.picture, "plain card survives JNI");
        NativeInbox.Page sealed = await(NativeInbox.readHistory(database, account, "702", null, 20));
        check(sealed.isSuccess() && sealed.messages.size() == 1, "encrypted card chat");
        NativeInbox.Message message = sealed.messages.get(0);
        check(message.card != null && message.card.shared && "Synthetic post".equals(message.card.title)
                && message.body.isEmpty() && "Synthetic post".equals(message.display()), "encrypted card survives JNI");
    }

    private static NativeInbox.Page await(Future<NativeInbox.Page> request) throws Exception {
        return request.get(10, TimeUnit.SECONDS);
    }

    private static void check(boolean passed, String message) {
        assertions++;
        if (!passed) throw new AssertionError(message);
    }
}
