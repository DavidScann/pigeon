package org.messengpui.nativeapp;

/** When the network is spared, and what that holds back of each download the app starts itself. */
public final class DataSaverTest {
    private static int checks;

    private static void check(boolean passed, String label) {
        if (!passed) throw new AssertionError(label);
        ++checks;
    }

    public static void main(String[] args) {
        boolean[] both = {false, true};
        for (boolean chosen : both)
            for (boolean android : both)
                for (boolean metered : both)
                    check(DataSaver.sparing(chosen, android, metered) == (metered && (chosen || android)),
                            "only on a metered network, by either switch");

        // A plain photo: its small version and its whole one both come from the network.
        check(!DataSaver.starts(false, false, true, true), "held, nothing of a plain photo is fetched");
        check(DataSaver.starts(false, false, true, false), "otherwise it is");
        check(!DataSaver.starts(false, false, false, true), "nor a plain video's still");
        // An encrypted one: the small version came with the message.
        check(DataSaver.starts(false, true, true, true), "the small version is read, which asks nothing");
        check(!DataSaver.starts(true, true, true, true), "but the whole photo waits");
        check(DataSaver.starts(true, true, true, false), "and follows by itself otherwise");
        // With a small version held, nothing more is due for a video or a plain still.
        for (boolean held : both) {
            check(!DataSaver.starts(true, true, false, held), "a video is not loaded in a row");
            check(!DataSaver.starts(true, false, true, held), "a fetched still is not fetched again");
        }

        check(DataSaver.refreshes(false, true) && !DataSaver.refreshes(true, true),
                "a saved profile picture that grew old waits");
        check(!DataSaver.refreshes(false, false) && !DataSaver.refreshes(true, false), "a fresh one is kept");
        check(DataSaver.reach(false, 12) == 12 && DataSaver.reach(true, 12) == 0,
                "older rows are asked for only at the very end");
        System.out.println("DataSaverTest passed " + checks + " checks");
    }
}
