package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Which theme each chat wears, and the list of themes it can be chosen from. Android-free: the screen
 * hands in where choices are kept and how the list is read, so that a host test can drive it.
 *
 * <p>Implementation choice, in this order: a theme picked on this device, then the theme the chat's
 * participants chose. A colour picked on this device goes before both ({@link #look}), and a photo picked on this
 * device lies behind any of them. A theme made for a
 * chat, or no longer offered, is in no list: it is read by its ID ({@link #fetch(long)}) and the picker
 * never shows it.
 */
final class ChatThemes {
    /** Choices by key, 0 for none. */
    interface Store {
        long get(String key);
        void put(String key, long id);
    }

    interface Source {
        /** The list kept on the phone. Asks nothing. */
        String[] cached();
        /** The server's list, or null. One request: a worker thread only. */
        String[] fetch();
        /** The kept themes that the list does not hold. Asks nothing. */
        String[] cachedWorn();
        /** One theme by its ID, or null. One request: a worker thread only. */
        String[] fetch(long id);
        /** The theme this chat's row named: 0 when no row has said, -1 when it named none. Asks nothing. */
        long named(String thread);
        /** The color of this chat's own messages where it wears no theme. Asks nothing. */
        int plain(String thread);
    }

    private final Store store;
    private final Source source;
    private volatile Map<Long, ChatTheme> list;
    /** Themes read one by one, which are newer than the list's. */
    private volatile Map<Long, ChatTheme> worn;
    private final Map<ChatTheme, ThemeLook> light = new HashMap<>(), dark = new HashMap<>();
    /** The last look made with a photo behind it, and what it was made of. */
    private ThemeLook over;
    private long overPhoto;
    private ChatTheme overTheme;
    private int overColor;
    private boolean overNight;

    ChatThemes(Store store, Source source) {
        this.store = store;
        this.source = source;
    }

    /** The themes of the list, in the server's order. The kept one is read on first need. */
    Map<Long, ChatTheme> list() {
        Map<Long, ChatTheme> held = list;
        if (held == null) list = held = ChatTheme.parse(source.cached());
        return held;
    }

    /** Asks the server for the list. A failed answer, or one with no theme, leaves the list as it was. */
    boolean fetch() {
        Map<Long, ChatTheme> read = ChatTheme.parse(source.fetch());
        if (read.isEmpty()) return false;
        list = read;
        return true;
    }

    /** Asks the server for one theme, for a chat that wears it. False when it could not be read. */
    boolean fetch(long id) {
        ChatTheme read = ChatTheme.parse(source.fetch(id)).get(id);
        if (read == null) return false;
        Map<Long, ChatTheme> next = new LinkedHashMap<>(worn());
        next.put(id, read);
        worn = next;
        return true;
    }

    private Map<Long, ChatTheme> worn() {
        Map<Long, ChatTheme> held = worn;
        if (held == null) worn = held = ChatTheme.parse(source.cachedWorn());
        return held;
    }

    /** The theme of this ID, listed or not, or null while it was not read. */
    ChatTheme theme(long id) {
        if (id <= 0) return null;
        ChatTheme one = worn().get(id);
        return one != null ? one : list().get(id);
    }

    /** The theme picked for this chat on this device, or 0. */
    long picked(String thread) { return store.get("device:" + thread); }

    void pick(String thread, long id) { store.put("device:" + thread, id); }

    /** The number of the person's own photo behind this chat on this device, or 0. */
    long photo(String thread) { return store.get("photo:" + thread); }

    void photo(String thread, long number) { store.put("photo:" + thread, number); }

    /**
     * The theme the chat's participants chose, or 0. What a row last said is kept, so that the chat
     * wears it again while offline.
     */
    long chosenForEveryone(String thread) {
        long named = source.named(thread), kept = store.get("server:" + thread);
        if (named == 0) return kept;
        long now = Math.max(0, named);
        if (now != kept) store.put("server:" + thread, now);
        return now;
    }

    /** What the chat wears, or null for the usual look. The same object while nothing changes. */
    ThemeLook look(String thread, boolean night, boolean colourPicked) {
        if (thread == null) return null;
        ChatTheme theme = colourPicked ? null : theme(picked(thread));
        if (theme == null && !colourPicked) theme = theme(chosenForEveryone(thread));
        long photo = photo(thread);
        if (photo > 0) return over(photo, theme, theme == null ? source.plain(thread) : 0, night);
        return theme == null ? null : look(theme, night);
    }

    private ThemeLook over(long photo, ChatTheme theme, int color, boolean night) {
        if (over == null || overPhoto != photo || overTheme != theme || overColor != color || overNight != night) {
            over = ThemeLook.of(theme, color, night, Long.toString(photo));
            overPhoto = photo;
            overTheme = theme;
            overColor = color;
            overNight = night;
        }
        return over;
    }

    /** How a chat in this theme looks. The same object while the theme is. */
    ThemeLook look(ChatTheme theme, boolean night) {
        // By the theme itself: a new list brings new themes, and with them new looks.
        Map<ChatTheme, ThemeLook> made = night ? dark : light;
        ThemeLook look = made.get(theme);
        if (look == null) made.put(theme, look = ThemeLook.of(theme, night));
        return look;
    }

    /** The ID of the theme this chat should wear, read yet or not, or 0. */
    long id(String thread, boolean colourPicked) {
        if (thread == null || colourPicked) return 0;
        long id = picked(thread);
        return id > 0 ? id : chosenForEveryone(thread);
    }

    /**
     * The theme this chat wears that has to be read from the server first: one that is not kept, or is kept
     * without its parts. 0 when there is nothing to read. Asks nothing itself.
     */
    long missing(String thread, boolean colourPicked) {
        long id = id(thread, colourPicked);
        if (id <= 0) return 0;
        ChatTheme theme = theme(id);
        return theme == null || theme.partial ? id : 0;
    }

    /** The themes that chats wear and the list does not hold: made for one chat, or no longer offered. */
    List<ChatTheme> unlisted() {
        List<ChatTheme> made = new ArrayList<>();
        for (ChatTheme theme : worn().values()) if (!list().containsKey(theme.id)) made.add(theme);
        return made;
    }

    /** The names to show in a picker, by ID. */
    Map<Long, String> names() {
        Map<Long, String> names = new LinkedHashMap<>();
        for (ChatTheme theme : list().values()) {
            names.put(theme.id, theme.label.isEmpty() ? "Theme " + (names.size() + 1) : theme.label);
        }
        return names;
    }
}
