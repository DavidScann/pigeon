package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.util.List;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * A full screen list of saved people: the ones the account blocked or restricted, each with its way back, or
 * the ones whose card can be sent. It only draws; the caller reads the people and decides what a tap does.
 * Names are never logged.
 */
final class PeopleScreen {
    static final String BLOCKED = SettingsRows.BLOCKED_ROW, UNBLOCK = "Unblock", EMPTY = "You haven't blocked anyone";
    /** Until Messenger's own list is in, an empty list says nothing about the account. */
    static final String NONE_SEEN = "No blocked people saved on this phone";
    /** Said above the list until Messenger's own list is in, and when it cannot be had. */
    static final String BLOCKED_NOTE = "Only people this app has seen are listed. Meta\u2019s Messenger may show more.";
    /** Said above the list once Messenger's own list is in. */
    static final String BLOCKED_LISTED_NOTE = "People you blocked on Messenger, and people this app has seen.";
    /** Facebook's page of everyone the account blocked, where the web client sends people too. */
    static final String BLOCKING_PAGE = "https://www.facebook.com/settings?tab=blocking";
    /** Under a person that Messenger itself listed. */
    static final String ON_MESSENGER = "Blocked on Messenger";
    static final String CARD = "Share contact", NOBODY = "No people found", SEARCH = "Search";
    static final String RESTRICTED = SettingsRows.RESTRICTED_ROW, UNRESTRICT = "Unrestrict",
            NONE_RESTRICTED = "You haven't restricted anyone";
    /** Messenger\u2019s own words, and that only restrictions made here are known. */
    static final String RESTRICTED_NOTE = "Chats with people you restrict will appear here instead of your inbox, "
            + "so you see less of them. Only people restricted in this app are listed.";

    /** Which list this is: blocked and restricted rows have their button; a card row is itself the choice. */
    enum Kind { BLOCKED, RESTRICTED, CARD }

    private final Activity activity;
    private final Palette palette;
    private final BiConsumer<TextView, String> picture;
    private final Consumer<SavedPeople.Person> chosen;
    private final Kind kind;
    /** On the restricted list, a tap on a person's name opens their chat. */
    private final Consumer<SavedPeople.Person> opened;
    private Dialog dialog;
    private TextView empty, note, quiet;
    /** Everyone, and those the typed text finds. A list, so that only the rows on the screen are made. */
    private List<SavedPeople.Person> people = java.util.Collections.emptyList(), shown = people;
    private final BaseAdapter adapter = new BaseAdapter() {
        @Override public int getCount() { return shown.size(); }
        @Override public Object getItem(int i) { return shown.get(i); }
        @Override public long getItemId(int i) { return i; }
        @Override public View getView(int i, View recycled, ViewGroup parent) {
            Row row = recycled instanceof Row ? (Row) recycled : new Row(dialog.getContext());
            row.show(shown.get(i));
            return row;
        }
    };
    private String typed = "";

    /**
     * {@code chosen} is the button's press, or for {@link Kind#CARD} the row's. {@code opened} is the
     * row's press on the restricted list, else null.
     */
    PeopleScreen(Activity activity, Palette palette, BiConsumer<TextView, String> picture, Kind kind,
            Consumer<SavedPeople.Person> chosen, Consumer<SavedPeople.Person> opened) {
        this.activity = activity;
        this.palette = palette;
        this.picture = picture;
        this.kind = kind;
        this.chosen = chosen;
        this.opened = opened;
    }

    /** The name, and under it a small muted line when Messenger itself listed the person. */
    private CharSequence label(SavedPeople.Person person) {
        if (kind != Kind.BLOCKED || !person.fromMessenger) return person.shown();
        android.text.SpannableString text = new android.text.SpannableString(person.shown() + "\n" + ON_MESSENGER);
        int from = person.shown().length() + 1;
        text.setSpan(new android.text.style.RelativeSizeSpan(0.8f), from, text.length(), 0);
        text.setSpan(new android.text.style.ForegroundColorSpan(palette.muted), from, text.length(), 0);
        return text;
    }

    private String buttonLabel() { return kind == Kind.RESTRICTED ? UNRESTRICT : UNBLOCK; }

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
        TextView title = ScreenParts.text(context,
                kind == Kind.BLOCKED ? BLOCKED : kind == Kind.RESTRICTED ? RESTRICTED : CARD, 21, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        ScreenParts.heading(title);
        LinearLayout content = FullScreen.frame(context, dialog, palette, back, title);
        ChatHeaderIcon.apply(back, ChatHeaderIcon.Icon.BACK, dp(48));
        typed = "";
        if (kind != Kind.CARD) {
            note = ScreenParts.text(context, kind == Kind.BLOCKED ? BLOCKED_NOTE : RESTRICTED_NOTE, 14,
                    palette.muted);
            note.setPadding(dp(16), dp(8), dp(16), dp(8));
            content.addView(note, new LinearLayout.LayoutParams(-1, -2));
            quiet = null;
            if (kind == Kind.BLOCKED) {
                // Facebook's own page, only when Messenger's own list could not be had.
                quiet = new TextView(context) {
                    @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
                };
                quiet.setText(SavedPeople.BLOCKED_FAILED);
                quiet.setTextSize(15);
                quiet.setTextColor(palette.link);
                quiet.setGravity(Gravity.CENTER_VERTICAL);
                quiet.setMinHeight(dp(48));
                quiet.setPadding(dp(16), 0, dp(16), 0);
                quiet.setFocusable(true);
                ScreenParts.touchable(quiet);
                quiet.setOnClickListener(view -> ChatLinks.open(activity, BLOCKING_PAGE));
                quiet.setVisibility(View.GONE);
                content.addView(quiet, new LinearLayout.LayoutParams(-1, -2));
            }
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
        empty = ScreenParts.text(context,
                kind == Kind.BLOCKED ? NONE_SEEN : kind == Kind.RESTRICTED ? NONE_RESTRICTED : NOBODY, 16, palette.muted);
        empty.setPadding(dp(16), dp(16), dp(16), dp(16));
        content.addView(empty, new LinearLayout.LayoutParams(-1, -2));
        ListView list = new ListView(context);
        list.setDivider(null);
        list.setItemsCanFocus(true);
        list.setClipToPadding(false);
        list.setPadding(0, 0, 0, dp(24));
        list.setAdapter(adapter);
        content.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));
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

    /** The blocked list once Messenger has answered, or failed to: its people, the note and the quiet line. */
    void loaded(SavedPeople.Blocked blocked) {
        if (!showing() || kind != Kind.BLOCKED) return;
        people = blocked.people;
        if (note != null) note.setText(blocked.full() ? BLOCKED_LISTED_NOTE : BLOCKED_NOTE);
        if (empty != null) empty.setText(blocked.full() ? EMPTY : NONE_SEEN);
        if (quiet != null) {
            quiet.setText(blocked.line);
            quiet.setVisibility(blocked.full() ? View.GONE : View.VISIBLE);
        }
        draw();
    }

    private void draw() {
        shown = SavedPeople.matching(people, typed);
        empty.setVisibility(shown.isEmpty() ? View.VISIBLE : View.GONE);
        adapter.notifyDataSetChanged();
    }

    private void choose(SavedPeople.Person person) {
        if (person != null && !MessengerSyncState.signingOut) chosen.accept(person);
    }

    private void open(SavedPeople.Person person) {
        if (person != null && !person.thread.isEmpty() && opened != null && !MessengerSyncState.signingOut) {
            dismiss();
            opened.accept(person);
        }
    }

    /** One person. It is used again for others while the list scrolls, so a tap reads who it shows now. */
    private final class Row extends LinearLayout {
        private final TextView circle, name, button;
        private SavedPeople.Person person;

        Row(Context context) {
            super(context);
            setGravity(Gravity.CENTER_VERTICAL);
            setMinimumHeight(dp(56));
            setPadding(dp(16), dp(6), dp(8), dp(6));
            circle = ScreenParts.text(context, "", 15, palette.ink);
            ScreenParts.inCenter(circle);
            circle.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
            addView(circle, new LayoutParams(dp(40), dp(40)));
            name = ScreenParts.text(context, "", 16, palette.ink);
            name.setPaddingRelative(dp(12), 0, dp(8), 0);
            addView(name, new LayoutParams(0, -2, 1));
            if (kind == Kind.RESTRICTED) {
                // The row opens the chat, which is in no list; its button is its own press.
                ScreenParts.touchable(name);
                name.setFocusable(true);
                name.setMinHeight(dp(48));
                name.setGravity(Gravity.CENTER_VERTICAL);
                name.setOnClickListener(view -> open(person));
            }
            if (kind == Kind.CARD) {
                button = null;
                setFocusable(true);
                ScreenParts.touchable(this);
                setOnClickListener(view -> choose(person));
                return;
            }
            button = new TextView(context) {
                @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            };
            button.setText(buttonLabel());
            button.setTextSize(15);
            button.setTextColor(palette.link);
            button.setGravity(Gravity.CENTER);
            button.setMinWidth(dp(48));
            button.setMinHeight(dp(48));
            button.setPadding(dp(12), 0, dp(12), 0);
            button.setFocusable(true);
            button.setOnClickListener(view -> choose(person));
            addView(button, new LayoutParams(-2, -2));
        }

        void show(SavedPeople.Person now) {
            if (person == null || !person.id.equals(now.id) || !person.name.equals(now.name)
                    || person.fromMessenger != now.fromMessenger) {
                InitialDrawable.fill(circle, now.id, now.name);
                name.setText(label(now));
                if (button != null) button.setContentDescription(buttonLabel() + " " + now.shown());
            }
            person = now;
            picture.accept(circle, now.id);
        }

        @Override public CharSequence getAccessibilityClassName() {
            return kind == Kind.CARD ? "android.widget.Button" : super.getAccessibilityClassName();
        }
    }
}
