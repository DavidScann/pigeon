package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.List;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * A full screen list of saved people: the ones the account blocked, each with Unblock, or the ones whose card
 * can be sent. It only draws; the caller reads the people and decides what a tap does. Names are never logged.
 */
final class PeopleScreen {
    static final String BLOCKED = SettingsRows.BLOCKED_ROW, UNBLOCK = "Unblock", EMPTY = "You haven't blocked anyone";
    /** Said above the list, since only people this app has seen can be on it. */
    static final String BLOCKED_NOTE = "Only people this app has seen are listed. Meta\u2019s Messenger may show more.";
    static final String CARD = "Share contact", NOBODY = "No people found", SEARCH = "Search";

    private final Activity activity;
    private final Palette palette;
    private final BiConsumer<TextView, String> picture;
    private final Consumer<SavedPeople.Person> chosen;
    private final boolean unblock;
    private Dialog dialog;
    private LinearLayout rows;
    private List<SavedPeople.Person> people = java.util.Collections.emptyList();
    private String typed = "";

    /** With {@code unblock}, each row has its button; else a tap on a row chooses the person. */
    PeopleScreen(Activity activity, Palette palette, BiConsumer<TextView, String> picture, boolean unblock,
            Consumer<SavedPeople.Person> chosen) {
        this.activity = activity;
        this.palette = palette;
        this.picture = picture;
        this.unblock = unblock;
        this.chosen = chosen;
    }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    boolean showing() { return dialog != null && dialog.isShowing(); }

    void dismiss() {
        if (dialog != null) dialog.dismiss();
        dialog = null;
    }

    void show(List<SavedPeople.Person> found) {
        dismiss();
        dialog = FullScreen.dialog(activity, palette);
        Context context = dialog.getContext();
        TextView back = ScreenParts.backButton(context, this::dismiss);
        back.setTextColor(palette.link);
        TextView title = ScreenParts.text(context, unblock ? BLOCKED : CARD, 21, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(title);
        LinearLayout content = FullScreen.column(context, dialog, palette, back, title);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, dp(48));
        typed = "";
        if (unblock) {
            TextView note = ScreenParts.text(context, BLOCKED_NOTE, 14, palette.muted);
            note.setPadding(dp(16), dp(8), dp(16), dp(8));
            content.addView(note, new LinearLayout.LayoutParams(-1, -2));
        } else {
            EditText search = new EditText(context);
            search.setSingleLine(true);
            search.setHint(SEARCH);
            search.setContentDescription(SEARCH);
            search.setSaveEnabled(false);
            search.addTextChangedListener(new TextWatcher() {
                public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                public void onTextChanged(CharSequence s, int start, int before, int count) {}
                public void afterTextChanged(Editable value) {
                    typed = value.toString();
                    draw();
                }
            });
            LinearLayout.LayoutParams field = new LinearLayout.LayoutParams(-1, -2);
            field.setMarginStart(dp(12));
            field.setMarginEnd(dp(12));
            content.addView(search, field);
        }
        rows = new LinearLayout(context);
        rows.setOrientation(LinearLayout.VERTICAL);
        content.addView(rows, new LinearLayout.LayoutParams(-1, -2));
        people = found;
        draw();
        FullScreen.show(dialog);
    }

    /** New people on a screen that is up. */
    void update(List<SavedPeople.Person> found) {
        if (!showing()) return;
        people = found;
        draw();
    }

    private void draw() {
        Context context = dialog.getContext();
        rows.removeAllViews();
        List<SavedPeople.Person> shown = SavedPeople.matching(people, typed);
        if (shown.isEmpty()) {
            TextView empty = ScreenParts.text(context, unblock ? EMPTY : NOBODY, 16, palette.muted);
            empty.setPadding(dp(16), dp(16), dp(16), dp(16));
            rows.addView(empty, new LinearLayout.LayoutParams(-1, -2));
        }
        for (SavedPeople.Person person : shown) rows.addView(row(context, person));
    }

    private LinearLayout row(Context context, SavedPeople.Person person) {
        LinearLayout row = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() {
                return unblock ? super.getAccessibilityClassName() : "android.widget.Button";
            }
        };
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(56));
        row.setPadding(dp(16), dp(6), dp(8), dp(6));
        TextView circle = ScreenParts.text(context, "", 15, palette.ink);
        ScreenParts.inCenter(circle);
        circle.setImportantForAccessibility(TextView.IMPORTANT_FOR_ACCESSIBILITY_NO);
        InitialDrawable.fill(circle, person.id, person.name);
        picture.accept(circle, person.id);
        row.addView(circle, new LinearLayout.LayoutParams(dp(40), dp(40)));
        TextView name = ScreenParts.text(context, person.shown(), 16, palette.ink);
        name.setPaddingRelative(dp(12), 0, dp(8), 0);
        row.addView(name, new LinearLayout.LayoutParams(0, -2, 1));
        if (unblock) {
            TextView button = new TextView(context) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            button.setText(UNBLOCK);
            button.setTextSize(15);
            button.setTextColor(palette.link);
            button.setGravity(Gravity.CENTER);
            button.setMinWidth(dp(48));
            button.setMinHeight(dp(48));
            button.setPadding(dp(12), 0, dp(12), 0);
            button.setFocusable(true);
            button.setContentDescription(UNBLOCK + " " + person.shown());
            button.setOnClickListener(view -> { if (!MessengerSyncState.signingOut) chosen.accept(person); });
            row.addView(button, new ViewGroup.LayoutParams(-2, -2));
        } else {
            row.setFocusable(true);
            ScreenParts.touchable(row);
            row.setOnClickListener(view -> { if (!MessengerSyncState.signingOut) chosen.accept(person); });
        }
        return row;
    }
}
