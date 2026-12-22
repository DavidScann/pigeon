package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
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
        check(ActiveNotices.CHATS+ActiveNotices.MISSED+2<=50, "budget includes sync and ring");
        System.out.println("ActiveNoticesTest passed " + checks + " checks");
    }
}
