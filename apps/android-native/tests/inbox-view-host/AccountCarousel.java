package org.messengpui.nativeapp;

import android.content.Context;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.List;

/** The pictures and how they turn need a device. Here is only whose they are. */
final class AccountCarousel extends LinearLayout {
    interface Host {
        List<Accounts.Account> all();
        void picture(TextView view, String account);
        String refusal();
        void turn(String account, java.util.function.Consumer<String> refused);
        void add();
        boolean connecting();
    }

    final String open, own;
    final Host host;

    AccountCarousel(Context context, Palette palette, Host host, String open, String own) {
        super(context);
        this.host = host;
        this.open = open;
        this.own = own;
    }
}
