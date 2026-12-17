package org.messengpui.nativeapp;

/** Durable Rust database boundary. A successful mutation reply follows SQLite COMMIT. */
final class NativeDatabase {
    static { System.loadLibrary("messenger_android"); }
    private NativeDatabase() {}
    static native String open(String path,String owner,String legacy,boolean create,boolean reset);
    static native String request(long handle,long revision,String request);
    static native boolean close(long handle);
}
