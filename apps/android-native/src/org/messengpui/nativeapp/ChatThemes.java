package org.messengpui.nativeapp;

import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Which theme each chat wears, and the list of themes it can be chosen from. Android-free: the screen
 * hands in where choices are kept and how the list is read, so that a host test can drive it.
 *
 * <p>Implementation choice, in this order: a theme picked on this device, then the theme the chat's
 * participants chose. A colour picked on this device goes before both ({@link #look}). A theme that the
 * kept list does not hold draws nothing: it is not fetched until the picker is opened.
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
        /** The theme this chat's row named: 0 when no row has said, -1 when it named none. Asks nothing. */
        long named(String thread);
    }

    private final Store store;
    private final Source source;
    private volatile Map<Long, ChatTheme> list;
    private final Map<ChatTheme, ThemeLook> light = new HashMap<>(), dark = new HashMap<>();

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

    /** The theme picked for this chat on this device, or 0. */
    long picked(String thread) { return store.get("device:" + thread); }

    void pick(String thread, long id) { store.put("device:" + thread, id); }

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
        if (thread == null || colourPicked) return null;
        long id = picked(thread);
        ChatTheme theme = id > 0 ? list().get(id) : null;
        if (theme == null) {
            id = chosenForEveryone(thread);
            theme = id > 0 ? list().get(id) : null;
        }
        if (theme == null) return null;
        // By the theme itself: a new list brings new themes, and with them new looks.
        Map<ChatTheme, ThemeLook> made = night ? dark : light;
        ThemeLook look = made.get(theme);
        if (look == null) made.put(theme, look = ThemeLook.of(theme, night));
        return look;
    }

    /**
     * The theme this chat wears that has to be read from the server first: one the kept list does not hold, or
     * holds without its parts. 0 when there is nothing to read. Asks nothing itself.
     */
    long missing(String thread, boolean colourPicked) {
        if (thread == null || colourPicked) return 0;
        long id = picked(thread);
        if (id <= 0) id = chosenForEveryone(thread);
        if (id <= 0) return 0;
        ChatTheme theme = list().get(id);
        return theme == null || theme.partial ? id : 0;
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
