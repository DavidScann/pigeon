package org.messengpui.nativeapp;

/** What the app's screen and a bubble count as being looked at, which decides read marks and notifications. */
public final class WatchedChatsTest {
    private static int checks;

    private static void check(boolean result, String name) {
        ++checks;
        if (!result) throw new AssertionError(name);
    }

    public static void main(String[] args) {
        MessengerSyncState.Screen app = new MessengerSyncState.Screen(false);
        MessengerSyncState.Screen bubble = new MessengerSyncState.Screen(true);
        check(!MessengerSyncState.watched() && !MessengerSyncState.seen(app) && !MessengerSyncState.open("5"),
                "nothing is looked at before a screen is resumed");
        check(!MessengerSyncState.seen(null) && !MessengerSyncState.open(null), "no screen and no chat");

        MessengerSyncState.watch(app, "5");
        check(MessengerSyncState.watched() && MessengerSyncState.seen(app) && MessengerSyncState.open("5")
                && !MessengerSyncState.open("6"), "the app's chat");

        MessengerSyncState.watch(bubble, "6");
        check(MessengerSyncState.open("6") && MessengerSyncState.seen(bubble), "the bubble's chat");
        check(!MessengerSyncState.open("5") && !MessengerSyncState.seen(app),
                "the chat behind an open bubble is not read and still notifies");
        check(MessengerSyncState.watching(app), "the app's screen stays in use");

        MessengerSyncState.watch(bubble, null);
        check(!MessengerSyncState.seen(app), "a bubble that has not drawn its chat yet covers the app too");

        MessengerSyncState.leave(bubble);
        check(MessengerSyncState.seen(app) && MessengerSyncState.open("5") && !MessengerSyncState.open("6"),
                "closing the bubble gives the app's chat back");

        MessengerSyncState.watch(bubble, "5");
        MessengerSyncState.leave(app);
        check(MessengerSyncState.watched() && MessengerSyncState.open("5") && !MessengerSyncState.watching(app),
                "one screen leaving does not forget the other");
        MessengerSyncState.leave(bubble);
        check(!MessengerSyncState.watched() && !MessengerSyncState.open("5"), "all gone");

        NoticeContent emptied = NoticeContent.seen("Chat name", 7);
        check(emptied.lines.size() == 1 && emptied.text.equals(NoticeContent.SEEN) && emptied.expiresMs == 0
                        && emptied.lines.get(0).text.equals(NoticeContent.SEEN) && !emptied.hidden,
                "a bubble's emptied notice holds no message");
        check(NoticeContent.seen(null, 7).title.equals("Messenger-rs"), "a title that is gone");
        System.out.println("WatchedChatsTest passed " + checks + " checks");
    }
}
