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
        int signOuts = 0, themed = 0;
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
        check(themed == 4, "the activities with palette colors, found " + themed);
    }
}
