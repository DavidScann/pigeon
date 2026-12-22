package org.messengpui.nativeapp;

import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Objects;
import java.util.function.Consumer;
import org.messengpui.nativeapp.NativeSendFlow.Kind;

/**
 * Unsubmitted signed-in text. A binding belongs to one exact chat and route.
 * Calls from the UI are ordered, including across a dispose/reopen. Callbacks
 * return on the UI thread. No operation can start a send by itself.
 */
interface ChatDrafts {
    final class Draft {
        static final Draft EMPTY = new Draft("", null);
        final String text;
        final NativeInboxCompose.Reply quote;
        /** The names inserted into the text, as {@link Mentions#encode} writes them; empty for none. */
        final String mentions;

        Draft(String text, NativeInboxCompose.Reply quote) { this(text, quote, ""); }

        Draft(String text, NativeInboxCompose.Reply quote, String mentions) {
            this.text = text;
            this.quote = quote;
            this.mentions = mentions;
        }

        boolean empty() { return text.isEmpty() && quote == null; }

        boolean same(Draft other) {
            return other != null && text.equals(other.text) && mentions.equals(other.mentions)
                    && Objects.equals(NativeInboxCompose.Reply.id(quote), NativeInboxCompose.Reply.id(other.quote));
        }
    }

    interface Slot {
        /** A null result means a read failed. Never follow it with an automatic overwrite. */
        void read(Consumer<Draft> done);
        void write(Draft draft, Consumer<Boolean> done);
        boolean current();
        void close();
    }

    Slot open(Kind kind, String thread);

    /** A null result leaves the received preview in place. An empty one is a reply-only draft. */
    default void preview(boolean encrypted, String thread, Consumer<String> done) {}
    default void invalidatePreviews() {}

    static String label(String text) {
        StringBuilder compact = new StringBuilder();
        boolean space = false;
        for (int i = 0, n = 0; i < text.length() && n < 161; n++) {
            int cp = text.codePointAt(i);
            i += Character.charCount(cp);
            if (Character.isWhitespace(cp) || Character.isSpaceChar(cp) || Character.isISOControl(cp)) {
                space = compact.length() > 0;
            } else {
                if (space) compact.append(' ');
                space = false;
                compact.appendCodePoint(cp);
            }
        }
        return compact.length() == 0 ? "Draft" : "Draft · " + compact;
    }

    /** Only for standalone views with no signed-in storage (including the offline fixture). */
    final class Memory implements ChatDrafts {
        private final Map<String, Draft> values = new LinkedHashMap<>();
        public Slot open(Kind kind, String thread) {
            final String key = kind.name() + ":" + thread;
            return new Slot() {
                boolean closed;
                public void read(Consumer<Draft> done) { done.accept(values.getOrDefault(key, Draft.EMPTY)); }
                public void write(Draft draft, Consumer<Boolean> done) {
                    values.remove(key);
                    if (!draft.empty()) values.put(key, draft);
                    if (values.size() > 64) values.remove(values.keySet().iterator().next());
                    done.accept(true);
                }
                public boolean current() { return !closed; }
                public void close() { closed = true; }
            };
        }
    }
}
