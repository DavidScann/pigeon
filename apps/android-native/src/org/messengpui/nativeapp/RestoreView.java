package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.Arrays;

/** The content of "Restore chat history". {@link RestoreHistory} says what is on it; {@link RestoreScreen} holds it. */
final class RestoreView {
    interface Host {
        /** As {@link NativeRestore#stateNative}. */
        String[] state();
        /** As {@link NativeRestore#startNative}. The PIN is cleared after the call. */
        boolean start(int step, byte[] pin);
    }

    private final Host host;
    private final Palette palette;
    final TextView heading, line, button, cost;
    final EditText pin;
    private RestoreHistory now;
    private int doing = RestoreHistory.LOOK;
    private boolean refused;

    RestoreView(LinearLayout content, Palette palette, Host host) {
        this.host = host;
        this.palette = palette;
        Context context = content.getContext();
        int side = ScreenParts.dp(context, 16);
        heading = ScreenParts.text(context, RestoreHistory.PROMPT, 20, palette.ink);
        heading.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        heading.setPadding(side, side, side, 0);
        content.addView(heading, new LinearLayout.LayoutParams(-1, -2));
        TextView explain = ScreenParts.text(context, RestoreHistory.EXPLAIN, 14, palette.muted);
        explain.setPadding(side, side, side, 0);
        content.addView(explain, new LinearLayout.LayoutParams(-1, -2));
        line = ScreenParts.text(context, "", 16, palette.ink);
        line.setPadding(side, side, side, 0);
        line.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        content.addView(line, new LinearLayout.LayoutParams(-1, -2));
        pin = new EditText(context);
        pin.setHint(RestoreHistory.PIN_HINT);
        pin.setTextColor(palette.ink);
        pin.setHintTextColor(palette.muted);
        pin.setSingleLine(true);
        pin.setInputType(InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_VARIATION_PASSWORD);
        // A password field turns to a typewriter face by itself, its hint too.
        pin.setTypeface(Typeface.create("sans-serif", Typeface.NORMAL));
        pin.setFilters(new InputFilter[] {new InputFilter.LengthFilter(RestoreHistory.DIGITS)});
        // The PIN goes nowhere but into the request: not to autofill, nor into a saved screen.
        pin.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        pin.setSaveEnabled(false);
        pin.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {}
            @Override public void afterTextChanged(Editable s) { enable(); }
        });
        content.addView(pin, inset(side));
        button = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setTextSize(16);
        button.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        button.setGravity(Gravity.CENTER);
        button.setMinHeight(ScreenParts.dp(context, 48));
        button.setFocusable(true);
        button.setOnClickListener(v -> pressed());
        content.addView(button, inset(side));
        cost = ScreenParts.text(context, RestoreHistory.COST, 12, palette.muted);
        cost.setPadding(side, side, side, 0);
        content.addView(cost, new LinearLayout.LayoutParams(-1, -2));
    }

    private static LinearLayout.LayoutParams inset(int side) {
        LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(-1, -2);
        place.topMargin = side;
        place.setMarginStart(side);
        place.setMarginEnd(side);
        return place;
    }

    /** Shows the present stage. Returns whether a step is running, so that it is worth looking again soon. */
    boolean refresh() {
        RestoreHistory next = RestoreHistory.read(host.state());
        if (next == null || now == null || next.stage != now.stage) refused = false;
        now = next;
        String text = now == null ? RestoreHistory.OFFLINE : refused ? RestoreHistory.NOT_STARTED : now.line(doing);
        if (!text.contentEquals(line.getText())) line.setText(text);
        line.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
        boolean asks = now != null && now.asksPin();
        if (!asks && pin.getText().length() > 0) pin.setText("");
        for (View part : new View[] {heading, pin, cost}) part.setVisibility(asks ? View.VISIBLE : View.GONE);
        String action = now == null ? "" : now.action();
        if (!action.contentEquals(button.getText())) button.setText(action);
        button.setVisibility(action.isEmpty() ? View.GONE : View.VISIBLE);
        enable();
        return now != null && now.stage == RestoreHistory.WORKING;
    }

    boolean joined() { return now != null && now.stage == RestoreHistory.JOINED; }

    private void enable() {
        boolean ready = now != null && (!now.asksPin() || RestoreHistory.complete(pin.getText()));
        button.setEnabled(ready);
        button.setTextColor(ready ? android.graphics.Color.WHITE : palette.muted);
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(ready ? palette.outgoing : palette.chip);
        ground.setCornerRadius(ScreenParts.dp(button.getContext(), 24));
        button.setBackground(ground);
    }

    /** Looking the storage up changes nothing, so it needs no tap when the screen opens. */
    void open() {
        refresh();
        if (now != null && now.stage == RestoreHistory.UNKNOWN) start(RestoreHistory.LOOK, new byte[0]);
    }

    private void pressed() {
        if (now == null || !button.isEnabled()) return;
        int step = now.step();
        if (step == RestoreHistory.NONE) return;
        if (step != RestoreHistory.PIN) {
            start(step, new byte[0]);
            return;
        }
        byte[] digits = RestoreHistory.bytes(pin.getText());
        pin.setText("");
        start(RestoreHistory.PIN, digits);
    }

    private void start(int step, byte[] digits) {
        boolean started;
        try {
            started = host.start(step, digits);
        } finally {
            Arrays.fill(digits, (byte) 0);
        }
        if (started) doing = step;
        refresh();
        if (!started && now != null) {
            refused = true;
            refresh();
        }
    }

    void clear() { pin.setText(""); }
}
