package org.messengpui.nativeapp;

import android.text.Editable;
import android.text.TextWatcher;

/** Shared by real composer/search EditTexts and the isolated native benchmark. */
public final class NativeInputCallbacks {
    public interface Recorder { void callbackNanos(long nanos); }
    private NativeInputCallbacks() {}
    public static TextWatcher watcher(Runnable change,Recorder recorder) {
        return new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence text,int start,int count,int after) {}
            @Override public void afterTextChanged(Editable value) {}
            @Override public void onTextChanged(CharSequence text,int start,int before,int count) {
                long began=recorder==null?0:System.nanoTime();
                try { change.run(); }
                finally { if(recorder!=null)recorder.callbackNanos(System.nanoTime()-began); }
            }
        };
    }
}
