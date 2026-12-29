package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.view.Gravity;
import android.view.View;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.LinearLayout;
import android.widget.Switch;
import android.widget.TextView;
import java.util.EnumMap;
import java.util.List;
import java.util.Map;

/**
 * The settings screen's content: who is signed in, then grouped rows with an icon, a title and the
 * present value. {@link SettingsRows} says what is there; this only draws it.
 */
final class SettingsList {
    interface Host {
        Drawable icon(SettingsRows.Row row);
        /** Paints the account's saved picture over the initial, when there is one. */
        void avatar(TextView picture);
        /** What stands in place of the picture and the name, or null for those. */
        default View head(String account, String name) { return null; }
        /** A row that is not a switch was pressed. */
        void press(SettingsRows.Id id);
        /** The person moved a switch. */
        void set(SettingsRows.Id id, boolean on);
    }

    /** One drawn row, kept so that a new value changes it where it is. */
    private static final class Drawn {
        View view, icon;
        TextView title, note;
        Switch toggle;
        boolean checked;
        SettingsRows.Row row;
    }

    private final LinearLayout content;
    private final Palette palette;
    private final Host host;
    private final Map<SettingsRows.Id, Drawn> drawn = new EnumMap<>(SettingsRows.Id.class);
    private String shape;

    SettingsList(LinearLayout content, Palette palette, Host host) {
        this.content = content;
        this.palette = palette;
        this.host = host;
    }

    /**
     * Shows these rows. While the same rows are there they change in place, so TalkBack keeps its
     * focus. An empty name leaves out the name and the picture.
     */
    void show(String account, String name, List<SettingsRows.Section> sections) {
        StringBuilder next = new StringBuilder(name);
        for (SettingsRows.Section section : sections) {
            next.append('\n').append(section.heading);
            for (SettingsRows.Row row : section.rows) next.append(' ').append(row.id);
        }
        if (!next.toString().equals(shape)) {
            shape = next.toString();
            build(account, name, sections);
        }
        for (SettingsRows.Section section : sections)
            for (SettingsRows.Row row : section.rows) bind(row);
    }

    /** Draws everything anew the next time. */
    void reset() { shape = null; }

    private void build(String account, String name, List<SettingsRows.Section> sections) {
        Context context = content.getContext();
        content.removeAllViews();
        drawn.clear();
        View head = name.isEmpty() ? null : host.head(account, name);
        if (head != null) content.addView(head, new LinearLayout.LayoutParams(-1, -2));
        else if (!name.isEmpty()) {
            host.avatar(ScreenParts.picture(content, NativeInboxAdapter.initial(name),
                    NativeInboxAdapter.avatarColor(account)));
            TextView shown = ScreenParts.text(context, name, 22, palette.ink);
            shown.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
            ScreenParts.heading(shown);
            ScreenParts.centered(content, shown, 16);
            // A heading brings its own room; rows without one need it here.
            if (sections.get(0).heading.isEmpty()) shown.setPadding(shown.getPaddingLeft(), shown.getPaddingTop(),
                    shown.getPaddingRight(), ScreenParts.dp(context, 16));
        }
        for (SettingsRows.Section section : sections) {
            if (!section.heading.isEmpty())
                content.addView(ScreenParts.sectionHeading(context, section.heading, palette.muted),
                        new LinearLayout.LayoutParams(-1, -2));
            for (SettingsRows.Row row : section.rows)
                content.addView(row(context, row), new LinearLayout.LayoutParams(-1, -2));
        }
    }

    private View row(Context context, SettingsRows.Row row) {
        final Drawn made = new Drawn();
        final boolean toggles = row.toggle;
        // One thing to TalkBack: the row, read as a button or as a switch with its state.
        LinearLayout view = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() {
                return toggles ? "android.widget.Switch" : "android.widget.Button";
            }

            @SuppressWarnings("deprecation") // setChecked(boolean) is what every supported version reads.
            @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(info);
                if (!toggles) return;
                info.setCheckable(true);
                info.setChecked(made.toggle.isChecked());
            }
        };
        made.view = view;
        view.setGravity(Gravity.CENTER_VERTICAL);
        view.setMinimumHeight(ScreenParts.dp(context, 56));
        view.setPaddingRelative(ScreenParts.dp(context, 16), ScreenParts.dp(context, 8),
                ScreenParts.dp(context, 16), ScreenParts.dp(context, 8));
        view.setFocusable(true);
        ScreenParts.touchable(view);

        made.icon = new View(context);
        made.icon.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        view.addView(made.icon,
                new LinearLayout.LayoutParams(ScreenParts.dp(context, 40), ScreenParts.dp(context, 40)));

        LinearLayout words = new LinearLayout(context);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPaddingRelative(ScreenParts.dp(context, 16), 0, ScreenParts.dp(context, 8), 0);
        made.title = ScreenParts.text(context, row.title, 16, palette.ink);
        words.addView(made.title, new LinearLayout.LayoutParams(-1, -2));
        made.note = ScreenParts.text(context, "", 14, palette.muted);
        words.addView(made.note, new LinearLayout.LayoutParams(-1, -2));
        view.addView(words, new LinearLayout.LayoutParams(0, -2, 1));

        if (toggles) {
            made.toggle = new Switch(context);
            made.checked = row.checked;
            made.toggle.setChecked(row.checked);
            // The row takes the taps and moves the switch, whose listener hears every change.
            made.toggle.setClickable(false);
            made.toggle.setFocusable(false);
            made.toggle.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            made.toggle.setOnCheckedChangeListener((button, checked) -> {
                if (checked == made.checked) return;
                made.checked = checked;
                host.set(row.id, checked);
            });
            view.addView(made.toggle, new LinearLayout.LayoutParams(-2, -2));
            view.setOnClickListener(v -> made.toggle.setChecked(!made.toggle.isChecked()));
        } else {
            view.setOnClickListener(v -> host.press(row.id));
        }
        drawn.put(row.id, made);
        return view;
    }

    private void bind(SettingsRows.Row row) {
        Drawn shown = drawn.get(row.id);
        // Settings asks every second. A switch that was pressed and refused has to go back all the same.
        if (row.same(shown.row) && (shown.toggle == null
                || shown.checked == row.checked && shown.toggle.isChecked() == row.checked)) return;
        shown.row = row;
        shown.view.setEnabled(row.enabled);
        shown.icon.setBackground(host.icon(row));
        shown.title.setTextColor(!row.enabled ? palette.subtle : row.danger ? palette.danger : palette.ink);
        if (!row.note.contentEquals(shown.note.getText())) shown.note.setText(row.note);
        shown.view.setMinimumHeight(ScreenParts.dp(content.getContext(), row.note.isEmpty() ? 56 : 72));
        shown.note.setVisibility(row.note.isEmpty() ? View.GONE : View.VISIBLE);
        if (shown.toggle == null) return;
        // Noted first, so that showing a value is not taken for the person choosing it.
        shown.checked = row.checked;
        shown.toggle.setChecked(row.checked);
        shown.toggle.setEnabled(row.enabled);
    }
}
