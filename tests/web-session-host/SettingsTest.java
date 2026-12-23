package org.messengpui.nativeapp;

import android.content.res.Configuration;
import java.util.List;
import org.messengpui.nativeapp.MessengerSyncState.Phase;
import org.messengpui.nativeapp.SettingsRows.Connection;

/**
 * What Settings offers in each state of the connection, under which labels and with which values; that
 * an account number is never a name; and what the Dark mode choice does to the colors.
 */
public final class SettingsTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    /** A line per group: each title, its second line when short, its switch and whether it is off. */
    private static String layout(SettingsRows.Facts facts) {
        StringBuilder out = new StringBuilder();
        for (SettingsRows.Section section : SettingsRows.of(facts)) {
            out.append(out.length() == 0 ? "" : "\n").append(section.heading).append(':');
            for (SettingsRows.Row row : section.rows) {
                out.append(" [").append(row.title);
                if (!row.note.isEmpty() && row.note.length() < 30) out.append(" = ").append(row.note);
                if (row.toggle) out.append(row.checked ? " on" : " off");
                if (!row.enabled) out.append(" disabled");
                out.append(']');
            }
        }
        return out.toString();
    }

    private static SettingsRows.Facts facts(Connection connection, boolean lists, boolean switches) {
        SettingsRows.Facts facts = new SettingsRows.Facts();
        facts.connection = connection;
        facts.lists = lists;
        facts.switches = switches;
        facts.previews = facts.notifications = true;
        return facts;
    }

    private static void expect(SettingsRows.Facts facts, String expected, String label) {
        String actual = layout(facts);
        check(expected.equals(actual), label + ":\n" + actual);
    }

    private static final String CHATS = "Chats: [Message requests] [Spam] [Archived chats]\n";
    private static final String PLAIN = "Preferences: [Dark mode = System] [Notifications & sounds = On]";

    private static final String SAVER = " [Data saver off] [Save photos off disabled]";

    private static final String ACTIVE = "\nActive status: [See when others are active on]";

    private static SettingsRows.Row saver(SettingsRows.Facts facts) {
        for (SettingsRows.Section section : SettingsRows.of(facts))
            for (SettingsRows.Row row : section.rows)
                if (row.id == SettingsRows.Id.DATA_SAVER) return row;
        throw new AssertionError("no data saver row");
    }

    private static void dataSaver() {
        SettingsRows.Facts facts = facts(Connection.LIVE, false, false);
        SettingsRows.Row row = saver(facts);
        check(row.toggle && !row.checked && row.enabled && row.note.equals(SettingsRows.DATA_SAVER_NOTE),
                "off until chosen");
        facts.dataSaver = true;
        check(saver(facts).checked && saver(facts).enabled, "chosen here");
        for (boolean chosen : new boolean[] {false, true}) {
            facts.dataSaver = chosen;
            facts.androidSaver = true;
            row = saver(facts);
            check(row.checked && !row.enabled && row.note.equals(SettingsRows.ANDROID_SAVER_NOTE),
                    "Android's own counts as on, and is not turned off here");
        }
    }

    private static void eachState() {
        SettingsRows.Facts live = facts(Connection.LIVE, true, true);
        live.sending = live.sharing = true;
        expect(live, CHATS + PLAIN + " [Notification previews on] [Data saver off] [Save photos off disabled]\n"
                + "Privacy & safety: [Typing and read receipts on] [Allow sending (beta) on]\n"
                + "Account: [Connection = Connected] [Log out]", "live");

        live.sending = false;
        live.sharing = false;
        live.previews = false;
        expect(live, CHATS + PLAIN + " [Notification previews off] [Data saver off] [Save photos off disabled]\n"
                + "Privacy & safety: [Typing and read receipts off disabled] [Allow sending (beta) off]\n"
                + "Account: [Connection = Connected] [Log out]", "sending off");

        expect(facts(Connection.CONNECTING, false, false),
                PLAIN + SAVER + "\nAccount: [Connection = Connecting\u2026] [Log out]", "connecting, nothing known yet");
        expect(facts(Connection.DISCONNECTED, true, false),
                CHATS + PLAIN + SAVER + "\nAccount: [Connection = Disconnected] [Log out]", "disconnected");
        expect(facts(Connection.EXPIRED, true, false),
                CHATS + PLAIN + SAVER + "\nAccount: [Connection = Session expired] [Log out]", "expired");
        expect(facts(Connection.FAILED, false, false),
                PLAIN + SAVER + "\nAccount: [Connection = Connection failed] [Log out]", "failed");

        SettingsRows.Facts gone = facts(Connection.SIGNED_OUT, false, false);
        gone.loggedOut = true;
        expect(gone, PLAIN + SAVER + "\nAccount: [Connection = Signed out]", "logged out: nothing left to log out of");
        // A log-out that could not finish leaves the account, and the way to try again.
        expect(facts(Connection.SIGNED_OUT, false, false),
                PLAIN + SAVER + "\nAccount: [Connection = Signed out] [Log out]", "log out failed");

        SettingsRows.Facts leaving = facts(Connection.SIGNING_OUT, true, true);
        leaving.dark = DarkMode.Choice.ON;
        expect(leaving, "Preferences: [Dark mode = On disabled] [Notifications & sounds = On disabled] [Data saver off disabled] [Save photos off disabled]\n"
                + "Account: [Connection = Logging out\u2026 disabled] [Log out disabled]", "while logging out");

        SettingsRows.Facts quiet = facts(Connection.LIVE, false, false);
        quiet.notifications = false;
        quiet.dark = DarkMode.Choice.OFF;
        expect(quiet, "Preferences: [Dark mode = Off] [Notifications & sounds = Off in Android settings] [Data saver off] [Save photos off disabled]\n"
                + "Account: [Connection = Connected] [Log out]", "notifications off in Android");
    }

    /** Both rows read what is saved: they need an account, its lists and no sign-out under way. */
    private static void peopleRows() {
        for (boolean account : new boolean[] {false, true})
            for (boolean lists : new boolean[] {false, true})
                for (Connection connection : new Connection[] {Connection.LIVE, Connection.SIGNING_OUT}) {
                    SettingsRows.Facts facts = facts(connection, lists, false);
                    facts.account = account;
                    String shown = layout(facts);
                    boolean offered = account && lists && connection == Connection.LIVE;
                    check(shown.contains("[Blocked]") == offered && shown.contains("[Your QR code]") == offered
                                    && shown.contains("[Restricted profiles]") == offered,
                            "people rows " + account + lists + connection + ":\n" + shown);
                }
    }

    private static void savePhotos() {
        SettingsRows.Facts facts = facts(Connection.LIVE, false, false);
        facts.canSavePhotos = true;
        expect(facts, PLAIN + " [Data saver off] [Save photos = Save photos you receive off]\nAccount: [Connection = Connected] [Log out]",
                "off by default");
        facts.savePhotos = true;
        expect(facts, PLAIN + " [Data saver off] [Save photos = Save photos you receive on]\nAccount: [Connection = Connected] [Log out]", "on");
        facts.canSavePhotos = false;
        expect(facts, PLAIN + SAVER + "\nAccount: [Connection = Connected] [Log out]", "not before Android 10");
        for (SettingsRows.Section section : SettingsRows.of(facts))
            for (SettingsRows.Row row : section.rows)
                if (row.id == SettingsRows.Id.SAVE_PHOTOS)
                    check(SettingsRows.SAVE_PHOTOS_OLD.equals(row.note), "and the row says why");
    }

    private static void appLock() {
        SettingsRows.Facts facts = facts(Connection.LIVE, false, false);
        facts.account = true;
        facts.screenLock = true;
        facts.lockAfter = "After 1 minute";
        expect(facts, PLAIN + SAVER + ACTIVE + "\nPrivacy & safety: [App lock off]\n"
                + "Account: [Connection = Connected] [Log out]", "offered to a signed-in account");
        facts.appLock = true;
        expect(facts, PLAIN + SAVER + ACTIVE + "\nPrivacy & safety: [App lock on] [Lock after = After 1 minute]\n"
                + "Account: [Connection = Connected] [Log out]", "on, with its delay");
        facts.screenLock = false;
        expect(facts, PLAIN + SAVER + ACTIVE + "\nPrivacy & safety: [App lock off disabled]\n"
                + "Account: [Connection = Connected] [Log out]", "no screen lock: it cannot be on");
        for (SettingsRows.Section section : SettingsRows.of(facts)) for (SettingsRows.Row row : section.rows)
            if (row.id == SettingsRows.Id.APP_LOCK)
                check(row.note.equals(SettingsRows.NO_SCREEN_LOCK), "and the row says why");
        check(SettingsRows.LOCK_NOTE.contains("does not encrypt"), "what it does not protect");
        facts.connection = Connection.SIGNING_OUT;
        check(!layout(facts).contains("App lock"), "not while logging out");
    }

    /** The one switch is about seeing others: nothing here offers to show that the user is active. */
    private static void activeStatus() {
        SettingsRows.Facts facts = facts(Connection.LIVE, true, true);
        facts.account = true;
        List<SettingsRows.Row> found = new java.util.ArrayList<>();
        for (SettingsRows.Section section : SettingsRows.of(facts))
            if (section.heading.equals("Active status")) found.addAll(section.rows);
        check(found.size() == 1 && found.get(0).id == SettingsRows.Id.SEE_ACTIVE, "one row in its section");
        SettingsRows.Row row = found.get(0);
        check(row.title.equals("See when others are active") && row.toggle && row.checked && row.enabled,
                "on until turned off");
        check(row.note.equals("This app does not show when you are active. Messenger may hide others\u2019 "
                + "status for that reason."), "what it says: " + row.note);
        facts.seeActive = false;
        check(layout(facts).contains("[See when others are active off]"), "off once chosen");
        facts.account = false;
        check(!layout(facts).contains("Active status"), "not without an account");
        facts.account = true;
        facts.connection = Connection.SIGNING_OUT;
        check(!layout(facts).contains("Active status"), "not while logging out");
    }

    private static void theSendingNotesKeepTheirLimits() {
        SettingsRows.Facts facts = facts(Connection.LIVE, true, true);
        String sending = "", activity = "";
        for (SettingsRows.Section section : SettingsRows.of(facts)) for (SettingsRows.Row row : section.rows) {
            if (row.id == SettingsRows.Id.SENDING) sending = row.note;
            if (row.id == SettingsRows.Id.ACTIVITY) activity = row.note;
            check(row.id != SettingsRows.Id.LOG_OUT || row.danger, "log out is marked");
            check(!row.title.toLowerCase(java.util.Locale.ROOT).contains("active"), "not without an account");
        }
        for (String limit : new String[] {"also marks it read for others", "check your phone",
                "never retries"})
            check(sending.contains(limit), "sending says: " + limit);
        check(activity.endsWith("Needs Allow sending."), "what receipts wait for");
    }

    private static void connectionInOneLine() {
        for (Phase phase : Phase.values()) {
            check(of(true, false, phase, "live") == Connection.SIGNING_OUT, "logging out comes first " + phase);
            check(of(false, true, phase, "live") == Connection.SIGNED_OUT, "then logged out " + phase);
            check(of(true, true, phase, "live") == Connection.SIGNING_OUT, "also over logged out " + phase);
        }
        check(of(false, false, Phase.STARTING, null) == Connection.CONNECTING, "starting");
        check(SettingsRows.connection(false, false, Phase.IDLE, true, null, "", false) == Connection.CONNECTING,
                "just asked to start");
        check(of(false, false, Phase.IDLE, null) == Connection.DISCONNECTED, "stopped service");
        check(of(false, false, Phase.NO_SESSION, null) == Connection.SIGNED_OUT, "no session");
        check(of(false, false, Phase.BROKEN, null) == Connection.FAILED, "unreadable session");
        check(of(false, false, Phase.RUNNING, null) == Connection.CONNECTING, "not reported yet");
        check(of(false, false, Phase.RUNNING, "live") == Connection.LIVE, "live");
        for (String status : new String[] {"starting", "bootstrapping", "connecting", "syncing"})
            check(of(false, false, Phase.RUNNING, status) == Connection.CONNECTING, status);
        check(of(false, false, Phase.RUNNING, "disconnected") == Connection.DISCONNECTED, "closed");
        check(of(false, false, Phase.RUNNING, "stopped") == Connection.DISCONNECTED, "stopped");
        check(SettingsRows.connection(false, false, Phase.RUNNING, false, "disconnected", "", true)
                == Connection.EXPIRED, "ended by Facebook");
        for (String error : new String[] {"logged_out", "invalid_session"})
            check(SettingsRows.connection(false, false, Phase.RUNNING, false, "failed", error, false)
                    == Connection.EXPIRED, error);
        check(SettingsRows.connection(false, false, Phase.RUNNING, false, "failed", "network", false)
                == Connection.FAILED, "failed");
    }

    private static Connection of(boolean signingOut, boolean signedOut, Phase phase, String status) {
        return SettingsRows.connection(signingOut, signedOut, phase, false, status, "", false);
    }

    private static void namesNotNumbers() {
        check("Sample Person".equals(SettingsRows.accountName(" Sample Person ", "7")), "a name");
        check("Person 2".equals(SettingsRows.accountName("Person 2", "7")), "a name with a digit");
        for (String saved : new String[] {null, "", "   ", "7", " 7 ", "100000000000001"})
            check(SettingsRows.accountName(saved, "7").isEmpty(), "not a name: " + saved);
    }

    private static void theChoiceAndItsColors() {
        final String[] saved = {null};
        DarkMode.Store store = new DarkMode.Store() {
            @Override public String get() { return saved[0]; }
            @Override public void put(String value) { saved[0] = value; }
        };
        check(DarkMode.choice(store) == DarkMode.Choice.SYSTEM, "System until chosen");
        for (DarkMode.Choice choice : DarkMode.Choice.values()) {
            DarkMode.save(store, choice);
            check(DarkMode.choice(store) == choice, "kept " + choice);
        }
        saved[0] = "purple";
        check(DarkMode.choice(store) == DarkMode.Choice.SYSTEM, "an unreadable value is System");
        List<String> labels = java.util.Arrays.asList(DarkMode.Choice.ON.label, DarkMode.Choice.OFF.label,
                DarkMode.Choice.SYSTEM.label);
        check(labels.equals(java.util.Arrays.asList("On", "Off", "System")), "wording " + labels);

        int day = Configuration.UI_MODE_NIGHT_NO, night = Configuration.UI_MODE_NIGHT_YES;
        int television = Configuration.UI_MODE_TYPE_TELEVISION;
        check(DarkMode.night(DarkMode.Choice.ON) == night && DarkMode.night(DarkMode.Choice.OFF) == day
                && DarkMode.night(DarkMode.Choice.SYSTEM) == 0, "the night bits");
        check(Palette.forUiMode(television | DarkMode.night(DarkMode.Choice.ON)) == Palette.DARK
                && Palette.forUiMode(DarkMode.night(DarkMode.Choice.OFF)) == Palette.LIGHT, "the palettes follow");
        check(DarkMode.changes(television | day, DarkMode.Choice.ON, day), "On changes a light screen");
        check(!DarkMode.changes(night, DarkMode.Choice.ON, day), "On leaves a dark screen");
        check(DarkMode.changes(night, DarkMode.Choice.OFF, night), "Off changes a dark screen");
        check(DarkMode.changes(night, DarkMode.Choice.SYSTEM, day), "System returns to a light system");
        check(!DarkMode.changes(day, DarkMode.Choice.SYSTEM, television | day), "nothing to redraw");
    }

    public static void main(String[] args) {
        eachState();
        dataSaver();
        appLock();
        activeStatus();
        savePhotos();
        peopleRows();
        theSendingNotesKeepTheirLimits();
        connectionInOneLine();
        namesNotNumbers();
        theChoiceAndItsColors();
        System.out.println("PASS " + checks + " settings assertions.");
    }
}
