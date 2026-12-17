package org.messengpui.nativeapp;

/** One live composer's send transaction, independent from screen render generations. */
public final class NativeSendCallbacks {
    public interface Editor {
        String text();
        void clear();
        void sendEnabled(boolean enabled);
    }
    public interface Acknowledgement { void complete(boolean accepted); default void cancel() {} }
    public interface Submitter { void submit(String body, Acknowledgement acknowledgement); }
    private final Editor editor;
    private final Submitter submitter;
    private long revision;
    private long ticket;
    private boolean pending;
    private boolean attached = true;
    public NativeSendCallbacks(Editor editor, Submitter submitter) {
        this.editor = editor; this.submitter = submitter;
    }
    public void changed() { revision++; }
    public void detach() { attached = false; }
    public boolean send() {
        String body = editor.text();
        if (!attached || pending || body.trim().isEmpty()) return false;
        pending = true;
        final long sendingRevision = revision;
        final long sendingTicket = ++ticket;
        editor.sendEnabled(false);
        submitter.submit(body, new Acknowledgement() {
            public void complete(boolean accepted) {
                // Retryable failures retain their pending ticket; acceptance settles only that send.
                if (!accepted || !pending || ticket != sendingTicket) return;
                pending = false;
                if (!attached) return;
                editor.sendEnabled(true);
                if (revision == sendingRevision) editor.clear();
            }
            public void cancel() {
                if (!pending || ticket != sendingTicket) return;
                pending=false;
                ticket++; // A delayed acceptance cannot clear text or settle the next send.
                if(attached)editor.sendEnabled(true);
            }
        });
        return true;
    }
}
