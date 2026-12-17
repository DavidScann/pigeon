package org.messengpui.nativeapp;

/** Small immutable input envelope. JSON encoding and chat state remain on the worker/Rust side. */
public final class CoreCommand {
    public final String type;
    public final long thread;
    public final long message;
    public final String text;
    public final long now;
    private CoreCommand(String type, long thread, long message, String text, long now) {
        this.type=type; this.thread=thread; this.message=message; this.text=text; this.now=now;
    }
    public static CoreCommand init() { return new CoreCommand("init",0,0,"",0); }
    public static CoreCommand barrier() { return new CoreCommand("barrier",0,0,"",0); }
    public static CoreCommand reset() { return new CoreCommand("reset",0,0,"",0); }
    public static CoreCommand reload() { return new CoreCommand("reload",0,0,"",0); }
    public static CoreCommand release() { return new CoreCommand("release",0,0,"",0); }
    public static CoreCommand threadsPage(String cursor) { return new CoreCommand("threads_page",0,0,cursor,0); }
    public static CoreCommand messagesPage(long thread,String cursor) { return new CoreCommand("messages_page",thread,0,cursor,0); }
    public static CoreCommand open(long thread) { return new CoreCommand("open_thread",thread,0,"",0); }
    public static CoreCommand close() { return new CoreCommand("close_thread",0,0,"",0); }
    public static CoreCommand draft(long thread,String text) { return new CoreCommand("set_draft",thread,0,text,0); }
    public static CoreCommand search(String query) { return new CoreCommand("search",0,0,query,0); }
    public static CoreCommand send(long thread,String text,long now) { return new CoreCommand("send_message",thread,0,text,now); }
    public static CoreCommand reaction(long thread,long message,String emoji) { return new CoreCommand("toggle_reaction",thread,message,emoji,0); }
    boolean coalescesWith(CoreCommand other) {
        return (type.equals("set_draft") || type.equals("search")) && type.equals(other.type) && thread==other.thread;
    }
}
