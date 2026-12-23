package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.messengpui.nativeapp.NotificationPlanner.Notice;

public final class ActiveNoticesTest {
    private static int checks;
    private static void check(boolean passed, String label) {
        if (!passed) throw new AssertionError(label);
        ++checks;
    }

    private static Notice notice(int n, String thread, String body) {
        return new Notice("m"+n,thread,"sender",body,100+n,"Title","Name");
    }

    private static ActiveNotices.Snapshot posted(ActiveNotices current, String... threads) {
        return current.snapshot(new HashSet<>(Arrays.asList(threads)));
    }

    private static ActiveNotices owned(String... threads) {
        ActiveNotices current = new ActiveNotices();
        current.switchOwner("account");
        int n = 0;
        for (String thread : threads)
            current.append(thread, Collections.singletonList(notice(++n, thread, "from " + thread)), false);
        return current;
    }

    private static List<String> bodies(List<Notice> lines) {
        List<String> bodies = new ArrayList<>();
        for (Notice line : lines) bodies.add(line.body);
        return bodies;
    }

    /** Each chat has its own notification; a swipe or a read touches that one only. */
    private static void perChat() {
        ActiveNotices current = owned("a","b");
        check(current.threads().size()==2 && !current.token("a").equals(current.token("b")), "one per chat");
        current.offer("b",true);
        current.reply("b",ReplyOutbox.Result.FAILED,"kept",500);
        String reply = current.replyToken("b");
        check("a".equals(current.dismiss(current.token("a"))), "dismiss a");
        check(!current.tracks("a") && current.tracks("b") && !current.empty(), "b and its summary stay");
        check(bodies(current.lines("b")).equals(Collections.singletonList("from b"))
                && current.reply("b")!=null && reply.equals(current.replyToken("b")), "b is untouched");
        current.remove("b");
        check(current.empty() && current.reply("b")==null && current.lines("b").isEmpty()
                && current.replyToken("b")==null, "the last chat takes the summary with it");
    }

    private static void bound() {
        ActiveNotices current = new ActiveNotices();
        current.switchOwner("account");
        for (int i=0; i<ActiveNotices.CHATS; i++) current.append("t"+i,Collections.singletonList(notice(i,"t"+i,"x")),false);
        current.append("t0",Collections.singletonList(notice(100,"t0","x")),true);
        check(current.threads().size()==ActiveNotices.CHATS && "t1".equals(current.oldestToEvict("new")),
                "the chat posted to longest ago is next");
        current.reply("new",ReplyOutbox.Result.UNKNOWN,"late",1);
        check(current.threads().size()==ActiveNotices.CHATS && !current.tracks("t1") && current.tracks("t0"),
                "a reply notice keeps the bound");
    }

    private static void replies() {
        ActiveNotices current = owned("a");
        check(current.replyToken("a")==null, "no Reply before the chat is known to be writable");
        check(current.offer("a",true) && !current.offer("a",true), "only a change needs a repost");
        String first = current.replyToken("a");
        check(first!=null && first.equals(current.replyToken("a")), "a quiet repost keeps the action");
        current.used("a","other");
        check(first.equals(current.replyToken("a")), "an unrelated token changes nothing");
        current.used("a",first);
        String second = current.replyToken("a");
        check(second!=null && !second.equals(first), "a used action is replaced");
        check(current.offer("a",false) && current.replyToken("a")==null, "switched off");
        current.offer("a",true);

        current.reply("a",ReplyOutbox.Result.SENDING,"mine",200);
        check(current.replyToken("a")==null, "no second reply while one is on its way");
        check(posted(current,"a").ids().equals(Collections.singletonList("m1")), "a reply is not rechecked");
        current.sent("a","reply:x","mine",200);
        check(current.reply("a")==null && current.replyToken("a")!=null
                && bodies(current.lines("a")).equals(Arrays.asList("from a","mine")), "a confirmed reply is a line");
        current.append("a",Collections.singletonList(notice(150,"a","later")),true);
        check(bodies(current.lines("a")).equals(Arrays.asList("from a","mine","later")), "in order after a new post");

        current.reply("a",ReplyOutbox.Result.UNKNOWN,"maybe",300);
        check(current.replyToken("a")==null, "no Reply until someone checks an unknown one");
        current.reply("a",ReplyOutbox.Result.FAILED,"again",400);
        check(current.replyToken("a")!=null, "a failed one can be typed again");

        List<ActiveNotices.Update> read = posted(current,"a").reconcile(Collections.emptyList());
        check(read.size()==1 && current.apply(read.get(0)), "both lines were read");
        check(current.tracks("a") && "again".equals(current.reply("a").text)
                && "Title".equals(current.reply("a").title), "the failure and its chat stay");
        check(posted(current,"a").reconcile(Collections.emptyList()).isEmpty(), "nothing left to recheck");

        ActiveNotices quiet = owned("a");
        quiet.sent("a","reply:y","mine",200);
        check(quiet.apply(posted(quiet,"a").reconcile(Collections.emptyList()).get(0)) && !quiet.tracks("a"),
                "reading removes a chat with only confirmed replies");
        quiet.sent("a","reply:z","mine",300);
        check(quiet.empty(), "and a confirmation does not bring it back");

        ActiveNotices swiped = owned("a");
        swiped.reply("a",ReplyOutbox.Result.FAILED,"old",200);
        swiped.append("a",Collections.singletonList(notice(9,"a","new")),false);
        check(swiped.reply("a")==null, "a swipe takes the reply with the lines");
    }

    private static void readMark() {
        ActiveNotices current = owned("a");
        current.append("a",Collections.singletonList(notice(2,"a","second")),true);
        String shown = current.newestReceived("a");
        check("m2".equals(shown), "stops at the newest line shown");
        current.sent("a","reply:x","mine",900);
        check("m2".equals(current.newestReceived("a")), "never at a reply");
        current.append("a",Collections.singletonList(notice(3,"a","third")),true);
        check("m3".equals(current.newestReceived("a")) && "m2".equals(shown), "an older action keeps its own stop");
        current.reply("b",ReplyOutbox.Result.FAILED,"only",1);
        check(current.newestReceived("b")==null, "a notice with no received line marks nothing");
    }

    private static String everything(NoticeContent content) {
        StringBuilder all = new StringBuilder(content.title).append('|').append(content.text);
        for (NoticeContent.Line line : content.lines) all.append('|').append(line.sender).append('|').append(line.text);
        return all.toString();
    }

    private static void content() {
        Notice received = new Notice("m1","a","sender","secret words",100,"Secret title","Secret name");
        Notice own = new Notice("reply:x","a","account","secret answer",200,null,null);
        ActiveNotices.Reply failed = new ActiveNotices.Reply(ReplyOutbox.Result.FAILED,"secret typed","Secret title",300);
        for (ActiveNotices.Reply reply : new ActiveNotices.Reply[]{null,failed}) {
            NoticeContent hidden = NoticeContent.of(Arrays.asList(received,own),reply,"account",false);
            check(hidden.hidden && hidden.lines.isEmpty() && !everything(hidden).toLowerCase().contains("secret"),
                    "hidden previews hold no name, text or reply");
        }
        check(NoticeContent.of(Collections.emptyList(),failed,"account",false).text.equals(NoticeContent.FAILED),
                "a hidden failure still says so");

        NoticeContent open = NoticeContent.of(Arrays.asList(received,own),null,"account",true);
        check(open.title.equals("Secret title") && open.lines.get(1).sender==null
                && open.text.equals("You: secret answer"), "own lines are the person's");
        for (ReplyOutbox.Result result : new ReplyOutbox.Result[]{
                ReplyOutbox.Result.SENDING,ReplyOutbox.Result.FAILED,ReplyOutbox.Result.UNKNOWN,
                ReplyOutbox.Result.KEPT}) {
            NoticeContent shown = NoticeContent.of(Collections.singletonList(received),
                    new ActiveNotices.Reply(result,"typed",null,300),"account",true);
            NoticeContent.Line last = shown.lines.get(shown.lines.size()-1);
            String status = result==ReplyOutbox.Result.SENDING ? "Sending"
                    : result==ReplyOutbox.Result.FAILED ? "Not sent. Open the chat"
                    : result==ReplyOutbox.Result.KEPT ? "Not sent. Saved as a draft" : "Not confirmed. Open the chat";
            check(last.sender==null && last.text.startsWith(status) && last.text.endsWith("\ntyped")
                    && shown.text.equals(last.text), "the reply and what became of it: "+result);
        }
        List<Notice> six = new ArrayList<>();
        for (int i=0; i<6; i++) six.add(notice(i,"a","x"+i));
        NoticeContent full = NoticeContent.of(six,failed,"account",true);
        check(full.lines.size()==ActiveNotices.LINES && full.lines.get(0).text.equals("x1"), "six lines with the reply");
        NoticeContent alone = NoticeContent.of(Collections.emptyList(),failed,"account",true);
        check(alone.title.equals("Secret title") && alone.lines.size()==1, "a reply alone keeps the chat's title");
    }

    private static Notice reaction(String id, String thread, String body, long at) {
        return new Notice("reaction:" + id, thread, "sender", body, at, "Title", "Name");
    }

    private static Set<Long> still(long... numbers) {
        Set<Long> found = new HashSet<>();
        for (long number : numbers) found.add(number);
        return found;
    }

    private static void reactions() {
        ActiveNotices current = new ActiveNotices();
        current.switchOwner("account");
        current.react(1, new Notice("reaction:x", "a", "account", "mine", 1, null, null));
        check(current.empty(), "the person's own reaction is never posted");
        current.react(5, reaction("m1", "a", "first", 500));
        check(current.tracks("a") && current.token("a") != null && current.onlyReactions("a")
                && current.newestReceived("a") == null, "a chat of its own, with nothing to mark read");
        check(posted(current, "a").ids().isEmpty(), "a reaction is not rechecked as a message");
        String token = current.token("a");
        current.react(6, reaction("m1", "a", "changed", 600));
        check(bodies(current.lines("a")).equals(Collections.singletonList("changed"))
                && !token.equals(current.token("a")), "one line per person and message, posted anew");
        check(Arrays.equals(current.reactionNumbers(), new long[] {6}), "only the newer number is asked about");
        current.append("a", Collections.singletonList(notice(1, "a", "hello")), true);
        check(!current.onlyReactions("a") && bodies(current.lines("a")).equals(Arrays.asList("hello", "changed")),
                "a message joins the reaction");
        // Reading the message leaves the reaction standing.
        ActiveNotices.Update read = posted(current, "a").reconcile(Collections.<Notice>emptyList()).get(0);
        check(current.apply(read) && current.tracks("a") && current.onlyReactions("a"), "the reaction stays");
        check(current.unreact(new long[] {6}, still(6)).isEmpty(), "a standing one is left alone");
        check(current.unreact(new long[0], still()).isEmpty() && current.tracks("a"),
                "one that was not asked about is not taken back");
        check(current.unreact(new long[] {6}, still()).equals(Collections.singletonList("a")) && current.empty(),
                "taken back with the reaction, and the notification with it");
        // Beside a message, only the reaction goes.
        current.append("b", Collections.singletonList(notice(2, "b", "kept")), false);
        current.react(7, reaction("m2", "b", "gone", 700));
        check(current.unreact(new long[] {7}, still()).equals(Collections.singletonList("b"))
                && bodies(current.lines("b")).equals(Collections.singletonList("kept")), "the message stays");
        current.react(8, reaction("m2", "b", "again", 800));
        current.append("b", Collections.singletonList(notice(3, "b", "new")), false);
        check(current.reactionNumbers().length == 0, "a swiped chat forgets its reactions");
        for (int i = 0; i < 10; i++) current.react(20 + i, reaction("n" + i, "c", "r" + i, 900 + i));
        check(current.lines("c").size() == ActiveNotices.LINES && current.reactionNumbers().length == 6,
                "six lines at most");
        current.remove("c");
        check(current.reactionNumbers().length == 0, "opening the chat retires them");
        for (int i = 0; i < ActiveNotices.CHATS; i++) current.react(100 + i, reaction("p", "t" + i, "x", i));
        check(current.threads().size() == ActiveNotices.CHATS && current.reactionNumbers().length == ActiveNotices.CHATS,
                "the oldest chat makes room");
        current.switchOwner("another");
        check(current.empty() && current.reactionNumbers().length == 0, "none outlives the account");
    }

    private static void likes() {
        ActiveNotices current = owned("a");
        check(current.likeToken("a") == null, "no Like before the chat is known to be writable");
        current.offer("a", true);
        String like = current.likeToken("a"), reply = current.replyToken("a");
        check(like != null && reply != null && !like.equals(reply) && like.equals(current.likeToken("a")),
                "its own identity, kept until used");
        current.used("a", like);
        check(!like.equals(current.likeToken("a")) && reply.equals(current.replyToken("a")),
                "using Like leaves Reply's identity");
        like = current.likeToken("a");
        current.used("a", reply);
        check(like.equals(current.likeToken("a")) && !reply.equals(current.replyToken("a")), "and the other way");
        current.reply("a", ReplyOutbox.Result.SENDING, "x", 500);
        check(current.likeToken("a") == null, "none while one is on its way");
        current.reply("a", ReplyOutbox.Result.UNKNOWN, "x", 500);
        check(current.likeToken("a") == null, "nor while nobody knows whether it arrived");
        current.reply("a", ReplyOutbox.Result.KEPT, "x", 500);
        check(current.likeToken("a") != null, "again once it is known not to have arrived");
        current.offer("a", false);
        check(current.likeToken("a") == null, "gone with Reply");
        current.react(1, reaction("m", "r", "x", 1));
        current.offer("r", true);
        check(current.replyToken("r") != null && current.likeToken("r") == null,
                "a chat with only a reaction has nothing to like");
        ActiveNotices alone = new ActiveNotices();
        alone.switchOwner("account");
        alone.reply("z", ReplyOutbox.Result.FAILED, "x", 1);
        alone.offer("z", true);
        check(alone.likeToken("z") == null, "nor a chat with only the reply");
    }

    public static void main(String[] args) {
        ActiveNotices current = new ActiveNotices();
        current.switchOwner("account");
        Notice a = notice(1,"a","first"), b = notice(2,"a","second"), c = notice(3,"b","another");
        Notice other = new Notice("own","a","account","mine",500,null,null);
        check(current.append("a", Arrays.asList(b,a,b,c,other),false).equals(Arrays.asList(a,b)),
                "chronological, unique, exact thread and no outgoing");
        current.append("b", Collections.singletonList(c),false);
        ActiveNotices.Snapshot first = posted(current,"a","b");
        check(first.ids().equals(Arrays.asList("m1","m2","m3")), "check only posted IDs");
        check(first.reconcile(Arrays.asList(b,c,a)).isEmpty(), "unchanged produces no work");
        Notice edit=notice(2,"a","edited");
        List<ActiveNotices.Update> changed = first.reconcile(Arrays.asList(c,edit));
        check(changed.size()==1 && changed.get(0).thread.equals("a") && changed.get(0).next.equals(Collections.singletonList(edit)),
                "withdrawn line disappears and edit is quiet");
        check(current.apply(changed.get(0)) && !current.apply(changed.get(0)), "publish at most once");
        ActiveNotices.Snapshot second = posted(current,"a","b");
        check(second.ids().equals(Arrays.asList("m2","m3")), "dropped messages stay out");
        changed = second.reconcile(Collections.singletonList(c));
        check(changed.size()==1 && changed.get(0).next.isEmpty(), "last line cancels");
        current.append("a",Collections.singletonList(notice(4,"a","fresh")),true);
        check(!current.apply(changed.get(0)), "an old recheck cannot cancel a fresh post");
        check(current.append("a",Collections.singletonList(a),false).size()==1, "a dismiss resets prior lines");
        check(posted(current,"a").ids().equals(Collections.singletonList("m1")) && !current.tracks("b"), "prune dismissed threads");
        for (Notice invalid : new Notice[]{notice(1,"elsewhere","moved"),
                new Notice("m1","a","other","test",101,null,null),
                new Notice("m1","a","sender","test",201,null,null)}) {
            check(posted(current,"a").reconcile(Collections.singletonList(invalid)).get(0).next.isEmpty(),
                    "mismatched thread, sender or timestamp never substitutes content");
        }
        ActiveNotices.Update cancel=posted(current,"a").reconcile(Collections.emptyList()).get(0);
        current.remove("a");
        check(!current.apply(cancel) && current.empty(), "opening while rechecking never brings lines back");
        List<Notice> burst = new ArrayList<>();
        for (int i=0; i<10; i++) burst.add(notice(i,"a","test"));
        check(current.append("a",burst,true).size()==6 && posted(current,"a").ids().get(0).equals("m4"),
                "six newest lines");
        for (int i=0; i<ActiveNotices.CHATS-1; i++) current.append("t"+i,Collections.singletonList(notice(i,"t"+i,"x")),false);
        check(current.oldestToEvict("a")==null && "a".equals(current.oldestToEvict("new")),"bounded by chat, refresh preserves capacity");
        current.append("new",Collections.singletonList(notice(33,"new","x")),false);
        check(!current.tracks("a") && current.tracks("new"),"oldest evicted");
        check(!current.switchOwner("account") && !current.empty(),"reconnect keeps visible lines");
        check(current.switchOwner("another") && current.empty(),"account change retires all lines");
        check(!current.belongsTo("account") && current.belongsTo("another"),"account change rejects a late post");
        List<Notice> hidden = ActiveNotices.privateLines(Arrays.asList(a,b));
        check(hidden.get(0).body==null && hidden.get(0).senderName==null && hidden.get(0).title==null,
                "no text or names retained in private mode");
        current.append("a",hidden,false);
        check(posted(current,"a").reconcile(ActiveNotices.privateLines(Arrays.asList(a,edit))).isEmpty(),
                "a hidden edit never requests an update with visible text");
        check(posted(current,"a").reconcile(ActiveNotices.privateLines(Collections.singletonList(b))).size()==1,
                "hidden lines still track read and unsent messages");
        check(posted(current,"a").reconcile(Arrays.asList(a,edit)).isEmpty(),
                "enabling previews never reveals a previously hidden message");
        String privateToken = current.token("a");
        check(privateToken != null && current.dismiss(null)==null && current.dismiss("other")==null,
                "an unknown dismissal has no effect");
        current.append("a",Collections.singletonList(a),true);
        String beforeEdit = current.token("a");
        check(!beforeEdit.equals(privateToken) && current.dismiss(privateToken)==null && current.tracks("a"),
                "a stale swipe cannot remove a new post");
        current.append("a",Collections.singletonList(a),false);
        String latest = current.token("a");
        ActiveNotices.Update quiet = posted(current,"a").reconcile(Collections.singletonList(notice(1,"a","corrected"))).get(0);
        check(current.apply(quiet) && latest.equals(current.token("a")), "quiet edit retains the dismissal identity");
        check("a".equals(current.dismiss(latest)) && current.empty() && current.dismiss(latest)==null,
                "swipe that raced a quiet edit also removes the replacement");
        current.append("a",Collections.singletonList(a),false);
        String cold=current.token("a");
        posted(current,"b");
        check(current.token("a")==null && current.dismiss(cold)==null,"retire tokens for vanished alerts");
        current.append("a",Collections.singletonList(a),false);
        String previousOwner=current.token("a");
        current.switchOwner("another-owner");
        current.append("a",Collections.singletonList(a),false);
        check(current.dismiss(previousOwner)==null && current.tracks("a"), "owner change isolates dismissals");
        check(ActiveNotices.CHATS+ActiveNotices.MISSED+3<=50, "budget includes sync, summary and ring");
        perChat();
        bound();
        replies();
        readMark();
        content();
        reactions();
        likes();
        System.out.println("ActiveNoticesTest passed " + checks + " checks");
    }
}
