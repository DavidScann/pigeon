package org.messengpui.nativeapp;

import android.app.AlertDialog;
import android.content.Context;
import android.content.res.Configuration;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.view.ContextThemeWrapper;
import android.view.View;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.LinearLayout;
import android.widget.Switch;
import android.widget.TextView;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.DirectoryStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** The drawn Settings rows, the question before Log out, and Dark mode's hold on the activities. */
public final class SettingsViewTest {
    private static int assertions;

    private static void check(boolean condition, String message) {
        assertions++;
        if (!condition) throw new AssertionError(message);
    }

    public static void main(String[] args) throws IOException {
        rowsAreDrawnWithTheirState();
        aSwitchReportsOnlyWhatThePersonChose();
        newValuesChangeTheRowsInPlace();
        theNameBlock();
        logOutAsksFirst();
        theAccountsActiveStatus();
        turningActiveStatusOffAsksFirst();
        restoreShowsEachStage();
        thePinIsAskedAboutAndCleared();
        darkModeIsPutOverTheActivity();
        wiring(Paths.get(args[0]));
        System.out.println("PASS " + assertions + " settings view assertions.");
    }

    private static final class Recorder implements SettingsList.Host {
        final List<String> events = new ArrayList<>();
        @Override public Drawable icon(SettingsRows.Row row) { return new GradientDrawable(); }
        @Override public void avatar(TextView picture) { events.add("avatar " + picture.getText()); }
        @Override public void press(SettingsRows.Id id) { events.add("press " + id); }
        @Override public void set(SettingsRows.Id id, boolean on) { events.add("set " + id + " " + on); }
    }

    private static final class Screen {
        final LinearLayout content = new LinearLayout(new Context());
        final Recorder host = new Recorder();
        final SettingsList list = new SettingsList(content, Palette.LIGHT, host);
        final SettingsRows.Facts facts = new SettingsRows.Facts();

        Screen() {
            facts.connection = SettingsRows.Connection.LIVE;
            facts.lists = facts.switches = facts.notifications = facts.previews = true;
        }

        Screen show(String name) {
            list.show("7", name, SettingsRows.of(facts));
            return this;
        }

        /** The row whose title is this, or null. */
        ViewGroup row(String title) {
            for (int i = 0; i < content.getChildCount(); i++) {
                View child = content.getChildAt(i);
                if (!(child instanceof LinearLayout)) continue;
                ViewGroup row = (ViewGroup) child;
                if (title.contentEquals(words(row, 0).getText())) return row;
            }
            return null;
        }

        static TextView words(ViewGroup row, int line) {
            return (TextView) ((ViewGroup) row.getChildAt(1)).getChildAt(line);
        }

        Switch toggle(String title) { return (Switch) row(title).getChildAt(2); }
    }

    private static AccessibilityNodeInfo node(View view) {
        AccessibilityNodeInfo info = new AccessibilityNodeInfo();
        view.onInitializeAccessibilityNodeInfo(info);
        return info;
    }

    private static void rowsAreDrawnWithTheirState() {
        Screen screen = new Screen();
        check(screen.show("").row(SettingsRows.BACKGROUND_ROW) == null, "no word of a restriction there is not");
        screen.facts.restricted = true;
        screen.show("").row(SettingsRows.BACKGROUND_ROW).performClick();
        check(screen.host.events.equals(Arrays.asList("press BACKGROUND")), "a restricted app says so and leads out");
        screen = new Screen();
        screen.facts.sending = screen.facts.account = true;
        screen.show("");
        ViewGroup requests = screen.row("Blocked");
        check(requests != null && requests.getChildCount() == 2, "a list row has an icon and its words");
        check("android.widget.Button".contentEquals(requests.getAccessibilityClassName()), "a list row is a button");
        check(!node(requests).isCheckable(), "a list row has no checked state");
        check(requests.isFocusable() && requests.getMinimumHeight() >= 48, "a row can be focused and is tall enough");
        check(Screen.words(requests, 1).getVisibility() == View.GONE, "no empty second line");
        check(requests.getChildAt(0).getImportantForAccessibility() == View.IMPORTANT_FOR_ACCESSIBILITY_NO,
                "the icon is not read");
        requests.performClick();
        check(screen.host.events.equals(Arrays.asList("press BLOCKED")), "pressing a row reports it");

        ViewGroup sending = screen.row("Allow sending (beta)");
        check("android.widget.Switch".contentEquals(sending.getAccessibilityClassName()), "a switch row is a switch");
        check(node(sending).isCheckable() && node(sending).isChecked(), "its state is on the row");
        check(screen.toggle("Allow sending (beta)").getImportantForAccessibility()
                == View.IMPORTANT_FOR_ACCESSIBILITY_NO, "the switch is not a second thing to read");
        check(!screen.toggle("Allow sending (beta)").isFocusable(), "nor a second stop");
        check("Connected".contentEquals(Screen.words(screen.row("Connection"), 1).getText()), "present value");
        check(Screen.words(screen.row("Log out"), 0).getCurrentTextColor() == Palette.LIGHT.danger,
                "log out is in the danger color");
    }

    private static void aSwitchReportsOnlyWhatThePersonChose() {
        Screen screen = new Screen();
        screen.show("");
        check(screen.host.events.isEmpty(), "drawing chooses nothing");
        ViewGroup activity = screen.row("Typing and read receipts");
        check(!activity.isEnabled() && !screen.toggle("Typing and read receipts").isEnabled(),
                "read receipts wait for sending");
        activity.performClick();
        check(screen.host.events.isEmpty() && !screen.toggle("Typing and read receipts").isChecked(),
                "a row that is off cannot be pressed");

        screen.row("Allow sending (beta)").performClick();
        check(screen.host.events.equals(Arrays.asList("set SENDING true")), "a tap chooses once");
        screen.facts.sending = screen.facts.sharing = true;
        screen.show("");
        check(screen.host.events.size() == 1, "showing a new value is not a choice");
        check(screen.toggle("Typing and read receipts").isChecked()
                && screen.row("Typing and read receipts").isEnabled(), "the row follows the value");
        screen.row("Typing and read receipts").performClick();
        check(screen.host.events.get(1).equals("set ACTIVITY false"), "and can then be chosen");
        // What was chosen was refused: the value shown comes from the facts, and is not reported back.
        screen.show("");
        check(screen.toggle("Typing and read receipts").isChecked() && screen.host.events.size() == 2,
                "a refused choice shows the present value again");
    }

    private static void newValuesChangeTheRowsInPlace() {
        Screen screen = new Screen();
        screen.show("Sample Person");
        ViewGroup connection = screen.row("Connection");
        screen.facts.connection = SettingsRows.Connection.DISCONNECTED;
        screen.facts.dark = DarkMode.Choice.ON;
        screen.show("Sample Person");
        check(screen.row("Connection") == connection, "the same row stays, so TalkBack keeps its place");
        check("Disconnected".contentEquals(Screen.words(connection, 1).getText()), "with the new state");
        check("On".contentEquals(Screen.words(screen.row("Dark mode"), 1).getText()), "and the new choice");
        screen.facts.switches = false;
        screen.show("Sample Person");
        check(screen.row("Allow sending (beta)") == null && screen.row("Notification previews") == null,
                "rows that may not be shown are gone");
        check(screen.row("Connection") != null, "the rest is drawn again");
    }

    private static void theNameBlock() {
        Screen screen = new Screen().show("Sample Person");
        TextView picture = (TextView) screen.content.getChildAt(0);
        TextView name = (TextView) screen.content.getChildAt(1);
        check("S".contentEquals(picture.getText()), "the initial stands in for a picture");
        check("Sample Person".contentEquals(name.getText()), "the saved name");
        check(screen.host.events.equals(Arrays.asList("avatar S")), "a saved picture is asked for once");
        Screen nameless = new Screen().show(SettingsRows.accountName("7", "7"));
        check(nameless.host.events.isEmpty(), "no picture block without a name");
        for (int i = 0; i < nameless.content.getChildCount(); i++) {
            View child = nameless.content.getChildAt(i);
            check(!(child instanceof TextView) || !"7".contentEquals(((TextView) child).getText()),
                    "an account number is never shown as a name");
        }
    }

    private static void logOutAsksFirst() {
        int[] signedOut = {0};
        AlertDialog question = LogOutQuestion.show(new Context(), () -> signedOut[0]++);
        check(question == AlertDialog.last && question.isShowing() && signedOut[0] == 0, "it asks before anything");
        check("Log out?".contentEquals(question.title) && "Cancel".contentEquals(question.negative)
                && "Log out".contentEquals(question.positive), "the question and its two answers");
        for (String told : new String[] {"sign-in", "unsent drafts", "keys for encrypted chats",
                "Saved messages stay on this phone", "will no longer open"})
            check(question.message.toString().contains(told), "it says: " + told);
        question.answerForTest(false);
        check(signedOut[0] == 0 && !question.isShowing(), "Cancel does nothing");
        LogOutQuestion.show(new Context(), () -> signedOut[0]++).answerForTest(true);
        check(signedOut[0] == 1, "Log out signs out once");
    }

    private static void theAccountsActiveStatus() {
        Screen screen = new Screen();
        screen.facts.account = true;
        screen.show("");
        ViewGroup own = screen.row("Active Status");
        check(own != null && "android.widget.Switch".contentEquals(own.getAccessibilityClassName()), "a switch row");
        check(!own.isEnabled() && !screen.toggle("Active Status").isEnabled() && !screen.toggle("Active Status").isChecked(),
                "disabled and off while loading or failed");
        check("This app does not show when you are active.".contentEquals(Screen.words(own, 1).getText()),
                "with the fallback text");
        own.performClick();
        check(screen.host.events.isEmpty(), "a switch that is not known is not pressed");
        check(screen.toggle("See when others are active").isEnabled() && screen.toggle("See when others are active").isChecked(),
                "seeing others is as it was");

        screen.facts.ownActive = ActiveStatus.State.ON;
        screen.show("");
        check(screen.row("Active Status") == own, "the same row, so TalkBack keeps its place");
        check(own.isEnabled() && screen.toggle("Active Status").isChecked(), "it follows the account");
        check("Show when you're active or recently active. You'll also see when others are."
                .contentEquals(Screen.words(own, 1).getText()), "with its subtitle");
        check(screen.host.events.isEmpty(), "showing the account's value is not a choice");
        own.performClick();
        check(screen.host.events.equals(Arrays.asList("set OWN_ACTIVE false")), "a tap reports once, sending on or off");
        // The row shows the account's value again; what was chosen is only reported.
        screen.show("");
        check(screen.toggle("Active Status").isChecked() && screen.host.events.size() == 1, "refused or asked: it stays on");

        screen.facts.ownActive = ActiveStatus.State.OFF;
        screen.show("");
        check(!screen.toggle("Active Status").isChecked() && screen.row("Active Status").isEnabled(), "off, and open");
        check(!screen.toggle("See when others are active").isEnabled() && !screen.toggle("See when others are active").isChecked(),
                "others' status follows the account when it is known");
        screen.row("See when others are active").performClick();
        check(screen.host.events.size() == 1, "and cannot be pressed");
        screen.row("Active Status").performClick();
        check(screen.host.events.get(1).equals("set OWN_ACTIVE true"), "turning on");

        screen.facts.ownActiveBusy = true;
        screen.show("");
        screen.row("Active Status").performClick();
        check(screen.host.events.size() == 2, "not again while a change is on its way");
    }

    private static void turningActiveStatusOffAsksFirst() {
        int[] asked = {0};
        AlertDialog question = ActiveStatusQuestion.show(new AlertDialog.Builder(new Context()), () -> asked[0]++);
        check(question == AlertDialog.last && question.isShowing() && asked[0] == 0, "it asks before anything");
        check("Turn off Active Status?".contentEquals(question.title) && "Cancel".contentEquals(question.negative)
                && "Turn off".contentEquals(question.positive), "the question and its two answers");
        check(question.message.toString().equals("Your friends and contacts won't see when you're active or recently "
                + "active. You'll still appear active in any other apps where Active Status is on."), "what it says");
        question.answerForTest(false);
        check(asked[0] == 0 && !question.isShowing(), "Cancel does nothing");
        ActiveStatusQuestion.show(new AlertDialog.Builder(new Context()), () -> asked[0]++).answerForTest(true);
        check(asked[0] == 1, "Turn off changes once");
    }

    private static final class Storage implements RestoreView.Host {
        String[] state = {"0", "", ""};
        boolean starts = true;
        final List<String> events = new ArrayList<>();
        byte[] given;
        Runnable confirmed;
        String message;
        @Override public String[] state() { return state; }
        @Override public boolean start(int step, byte[] pin) {
            events.add(step + ":" + new String(pin, StandardCharsets.US_ASCII));
            given = pin;
            if (starts) state = new String[] {"1", "", ""};
            return starts;
        }
        @Override public void ask(String title, String message, Runnable confirmed) {
            this.message = title + " " + message;
            this.confirmed = confirmed;
        }
        void is(int stage, String tries, String why) { state = new String[] {"" + stage, tries, why}; }
    }

    private static void restoreShowsEachStage() {
        Storage storage = new Storage();
        RestoreView view = new RestoreView(new LinearLayout(new Context()), Palette.LIGHT, storage);
        view.open();
        check(storage.events.equals(Arrays.asList("0:")), "opening only looks the storage up");
        check(view.line.getText().toString().startsWith("Checking"), "it says so");
        check(view.pin.getVisibility() == View.GONE && view.button.getVisibility() == View.GONE, "nothing to press");
        String[][] stages = {
            {"2", "9", "9 PIN tries are left.", "Restore now"}, {"3", "", "Chat history can be restored", ""},
            {"4", "", "This account has no secure storage", ""}, {"5", "", "Your secure storage has no PIN", ""},
            {"6", "3", "3 PIN tries are left. This app stops here", ""}, {"7", "8", "Incorrect PIN. 8", "Restore now"},
            {"8", "", "Messenger did not confirm", "Try again"}, {"9", "", "Couldn\u2019t restore your chats.", "Try again"}};
        for (String[] stage : stages) {
            storage.is(Integer.parseInt(stage[0]), stage[1], "");
            check(!view.refresh(), "no step is running");
            check(view.line.getText().toString().startsWith(stage[2]), stage[0] + ": " + view.line.getText());
            check(stage[3].contentEquals(view.button.getText()), "its button");
            check((view.pin.getVisibility() == View.VISIBLE) == (stage[0].equals("2") || stage[0].equals("7")), "the PIN");
        }
        storage.is(8, "", "no answer");
        view.refresh();
        view.button.performClick();
        check(storage.events.get(1).equals("2:") && storage.confirmed == null, "a kept request is sent again as it was");
        check(view.refresh() && view.line.getText().toString().startsWith("Restoring"), "a change is running");
        storage.state = null;
        view.refresh();
        check(RestoreHistory.OFFLINE.contentEquals(view.line.getText()), "no session");
        check(RestoreHistory.read(new String[] {"12", "", ""}) == null && RestoreHistory.read(new String[] {"x", "", ""}) == null,
                "an unknown stage offers nothing");
    }

    private static void thePinIsAskedAboutAndCleared() {
        Storage storage = new Storage();
        storage.is(2, "9", "");
        RestoreView view = new RestoreView(new LinearLayout(new Context()), Palette.LIGHT, storage);
        view.open();
        check(storage.events.isEmpty() && !view.button.isEnabled(), "a PIN is needed");
        for (String bad : new String[] {"12345", "1234567", "12345a"}) {
            view.pin.setText(bad);
            check(!view.button.isEnabled(), "not a PIN");
        }
        view.pin.setText("123457");
        check(view.button.isEnabled(), "six digits");
        view.button.performClick();
        check(storage.events.isEmpty() && storage.message.contains("one of your 9 PIN tries")
                && storage.message.contains("remove it again"), "it asks and names both costs");
        storage.confirmed.run();
        check(storage.events.equals(Arrays.asList("1:123457")), "sent once");
        check(view.pin.getText().length() == 0 && Arrays.equals(storage.given, new byte[6]), "and cleared");
        storage.confirmed.run();
        check(storage.events.size() == 1, "an old answer sends nothing");

        storage.is(7, "8", "");
        view.refresh();
        view.pin.setText("123457");
        storage.starts = false;
        view.button.performClick();
        storage.confirmed.run();
        check(RestoreHistory.NOT_STARTED.contentEquals(view.line.getText()), "a refused PIN is not tried twice");
        view.pin.setText("765432");
        view.clear();
        check(view.pin.getText().length() == 0 && !view.pin.isSaveEnabled(), "leaving clears it");
    }

    private static void darkModeIsPutOverTheActivity() {
        Context device = new Context();
        Context.preferencesForTest.clear();
        check(DarkMode.choice(DarkMode.of(device)) == DarkMode.Choice.SYSTEM, "System until chosen");
        ContextThemeWrapper activity = new ContextThemeWrapper();
        DarkMode.attach(activity, device);
        check(activity.overrideForTest == null, "System leaves the configuration alone");
        for (DarkMode.Choice choice : new DarkMode.Choice[] {DarkMode.Choice.ON, DarkMode.Choice.OFF}) {
            DarkMode.save(DarkMode.of(device), choice);
            activity = new ContextThemeWrapper();
            DarkMode.attach(activity, device);
            Configuration over = activity.overrideForTest;
            check(over != null && over.uiMode == (choice == DarkMode.Choice.ON
                    ? Configuration.UI_MODE_NIGHT_YES : Configuration.UI_MODE_NIGHT_NO), "only the night bits");
            check(over.fontScale == 0, "the person's font size stays");
        }
        Context.preferencesForTest.clear();
    }

    /** Rules of the whole app that no one class shows. */
    private static void wiring(Path source) throws IOException {
        int signOuts = 0, themed = 0, changes = 0, changeCalls = 0;
        try (DirectoryStream<Path> files = Files.newDirectoryStream(source, "*.java")) {
            for (Path file : files) {
                String text = new String(Files.readAllBytes(file), StandardCharsets.UTF_8);
                String name = file.getFileName().toString();
                // signOut() runs only as the answer to the question.
                Matcher call = Pattern.compile("(?<!void )\\bsignOut\\(\\)|::signOut\\b").matcher(text);
                while (call.find()) {
                    signOuts++;
                    check(name.equals("WebSessionStatusActivity.java") && text.substring(0, call.start())
                            .endsWith("LogOutQuestion.show(this, this"), name + " signs out without asking");
                }
                // The account's Active Status changes in one place, which turning off reaches only through its question.
                Matcher change = Pattern.compile("(?<!void )\\bsendOwnActive\\(").matcher(text);
                while (change.find()) {
                    changes++;
                    String before = text.substring(0, change.start());
                    check(name.equals("WebSessionStatusActivity.java")
                            && (before.endsWith("ActiveStatusQuestion.show(new ChatQuestion(this), () -> ")
                                    || before.endsWith("case CHANGE:\n                ")),
                            name + " changes Active Status without asking");
                }
                if (!name.equals("NativeCatalog.java") && text.contains("setActiveStatusNative(")) {
                    changeCalls++;
                    check(name.equals("WebSessionStatusActivity.java"), name + " changes Active Status");
                }
                if (text.contains("Palette.forUiMode(") && text.contains(" extends Activity")) {
                    themed++;
                    check(text.contains("DarkMode.attach(this, base)"), name + " ignores the Dark mode choice");
                }
            }
        }
        // A row without its own mark would show Log out's.
        String screen = new String(Files.readAllBytes(source.resolve("SettingsScreen.java")), StandardCharsets.UTF_8);
        for (SettingsRows.Id id : SettingsRows.Id.values()) check(screen.contains("case " + id + ":"), id + " has no icon");
        check(signOuts == 1, "one way to sign out, found " + signOuts);
        check(changes == 2 && changeCalls == 1, "two ways to Active Status's one change, found " + changes + " and " + changeCalls);
        check(themed == 4, "the activities with palette colors, found " + themed);
    }
}
