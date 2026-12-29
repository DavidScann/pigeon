package org.messengpui.nativeapp;

import android.annotation.SuppressLint;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Bitmap;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.widget.BaseAdapter;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;

/** The sheet with everyone of a group during its call: who is in it, and who can be rung. */
@SuppressLint("ViewConstructor")
final class CallPeople extends LinearLayout {
    interface Host {
        /** A saved picture, or null while it is not read; {@link #refresh} follows then. */
        Bitmap face(String person);
        void ring(String[] people);
    }

    /** From so many on, they are searched. */
    private static final int MANY = 15;
    private static final Palette PALETTE = Palette.DARK;

    private final Host host;
    private final EditText query;
    private final TextView everyone;
    private final BaseAdapter adapter;
    private List<CallParty.Guest> all = new ArrayList<>(), rows = new ArrayList<>();
    private String[] absent = {};

    CallPeople(Context context, Host host) {
        super(context);
        this.host = host;
        setOrientation(VERTICAL);
        LinearLayout top = new LinearLayout(context);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setPadding(dp(20), dp(16), dp(12), dp(8));
        TextView title = ScreenParts.text(context, "People", 20, PALETTE.ink);
        title.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        ScreenParts.heading(title);
        top.addView(title, new LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        everyone = pill(context, "Ring everyone");
        everyone.setOnClickListener(view -> { view.setEnabled(false); host.ring(absent); });
        top.addView(everyone);
        addView(top, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        query = new EditText(context);
        query.setHint("Search");
        query.setSingleLine();
        query.setVisibility(GONE);
        ScreenParts.searchBox(this, query, PALETTE, 16);
        query.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence text, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence text, int start, int before, int count) {}
            @Override public void afterTextChanged(Editable text) { filter(); }
        });
        ListView list = new ListView(context);
        list.setDivider(null);
        list.setSelector(android.R.color.transparent);
        list.setItemsCanFocus(true);
        list.setClipToPadding(false);
        list.setPadding(0, 0, 0, dp(12));
        adapter = new BaseAdapter() {
            @Override public int getCount() { return rows.size(); }
            @Override public Object getItem(int at) { return rows.get(at); }
            @Override public long getItemId(int at) { return at; }
            @Override public boolean areAllItemsEnabled() { return false; }
            @Override public boolean isEnabled(int at) { return false; }
            @Override public View getView(int at, View old, ViewGroup parent) {
                Row row = old == null ? new Row(getContext()) : (Row) old;
                row.show(rows.get(at));
                return row;
            }
        };
        list.setAdapter(adapter);
        addView(list, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
    }

    /** @param absent whom "Ring everyone" rings, which is nobody where that is not offered */
    void show(List<CallParty.Guest> people, String[] absent) {
        all = people;
        this.absent = absent;
        everyone.setEnabled(true);
        everyone.setVisibility(absent.length > 1 ? VISIBLE : INVISIBLE);
        query.setVisibility(people.size() >= MANY ? VISIBLE : GONE);
        filter();
    }

    /** A picture was read. */
    void refresh() { adapter.notifyDataSetChanged(); }

    private void filter() {
        rows = CallParty.found(all, query.getText().toString());
        adapter.notifyDataSetChanged();
    }

    /** What is behind stays in sight, and the sheet keeps its height while one searches. */
    @Override protected void onMeasure(int width, int height) {
        int most = getResources().getDisplayMetrics().heightPixels * 3 / 4, room = MeasureSpec.getSize(height);
        if (MeasureSpec.getMode(height) != MeasureSpec.UNSPECIFIED) most = Math.min(most, room);
        int needs = dp(76 + 64 * all.size()) + (query.getVisibility() == GONE ? 0 : dp(64));
        super.onMeasure(width, MeasureSpec.makeMeasureSpec(Math.min(most, needs), MeasureSpec.EXACTLY));
    }

    private TextView pill(Context context, String label) {
        TextView pill = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
            @Override public void setEnabled(boolean on) { super.setEnabled(on); setAlpha(on ? 1 : 0.4f); }
        };
        pill.setText(label);
        pill.setTextSize(15);
        pill.setTextColor(PALETTE.ink);
        pill.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        pill.setGravity(Gravity.CENTER);
        pill.setSingleLine();
        pill.setPadding(dp(18), 0, dp(18), 0);
        pill.setMinHeight(dp(48));
        GradientDrawable round = new GradientDrawable();
        round.setColor(0x26ffffff);
        round.setCornerRadius(dp(24));
        // It looks smaller than what can be touched.
        pill.setBackground(new android.graphics.drawable.InsetDrawable(new RippleDrawable(ColorStateList.valueOf(0x40ffffff), round, null), 0, dp(5), 0, dp(5)));
        pill.setPadding(dp(18), 0, dp(18), 0);
        return pill;
    }

    private final class Row extends LinearLayout {
        private final ImageView face;
        private final TextView name, state, ring;

        Row(Context context) {
            super(context);
            setGravity(Gravity.CENTER_VERTICAL);
            setMinimumHeight(dp(64));
            setPadding(dp(20), dp(4), dp(12), dp(4));
            face = new ImageView(context);
            face.setScaleType(ImageView.ScaleType.CENTER_CROP);
            face.setOutlineProvider(new ViewOutlineProvider() {
                @Override public void getOutline(View view, Outline outline) { outline.setOval(0, 0, view.getWidth(), view.getHeight()); }
            });
            face.setClipToOutline(true);
            addView(face, new LayoutParams(dp(44), dp(44)));
            LinearLayout words = new LinearLayout(context);
            words.setOrientation(VERTICAL);
            name = line(context, 16, PALETTE.ink);
            state = line(context, 14, PALETTE.muted);
            words.addView(name);
            words.addView(state);
            LayoutParams between = new LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1);
            between.setMarginStart(dp(14));
            between.setMarginEnd(dp(12));
            addView(words, between);
            ring = pill(context, "Ring");
            addView(ring);
        }

        private TextView line(Context context, int size, int color) {
            TextView line = ScreenParts.text(context, "", size, color);
            line.setSingleLine();
            line.setEllipsize(android.text.TextUtils.TruncateAt.END);
            return line;
        }

        void show(CallParty.Guest guest) {
            Bitmap picture = host.face(guest.id);
            if (picture != null) face.setImageBitmap(picture);
            else face.setImageDrawable(new InitialDrawable(NativeInboxAdapter.avatarColor(guest.id), NativeInboxAdapter.initial(guest.name)));
            name.setText(guest.name);
            state.setText(guest.ringing ? CallParty.RINGS : guest.muted ? "In call, muted" : "In call");
            state.setVisibility(guest.away ? GONE : VISIBLE);
            ring.setVisibility(guest.away ? VISIBLE : GONE);
            ring.setEnabled(true);
            ring.setContentDescription("Ring " + guest.name);
            ring.setOnClickListener(view -> { view.setEnabled(false); host.ring(new String[]{guest.id}); });
        }
    }

    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }
}
