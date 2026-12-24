package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.DatePickerDialog;
import android.app.TimePickerDialog;
import android.content.Intent;
import android.provider.Settings;
import android.text.format.DateFormat;
import android.widget.Toast;
import java.time.Instant;
import java.time.LocalDate;
import java.time.ZoneId;
import java.util.Date;
import java.util.function.Consumer;

/** A reminder is private to this phone. Only choosing a time writes anything. */
final class ReminderPicker {
    private final Activity activity;
    private final Consumer<AlertDialog> show;
    private final String account, thread, id;

    ReminderPicker(Activity activity, Consumer<AlertDialog> show, String account, NativeInbox.Message row) {
        this.activity = activity;
        this.show = show;
        this.account = account;
        thread = row.threadId;
        id = row.id;
    }

    private Reminder item(long at) { return new Reminder(account, thread, id, at); }

    void open() {
        long saved = ReminderReceiver.saved(activity, item(0));
        if (!ReminderReceiver.allowed(activity)) {
            AlertDialog.Builder ask = new ChatQuestion(activity).setTitle("Notifications are off")
                    .setMessage("Turn on notifications for reminders on this phone.")
                    .setPositiveButton("Settings", (d, which) -> {
                        try {
                            activity.startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                                    .putExtra(Settings.EXTRA_APP_PACKAGE, activity.getPackageName()));
                        } catch (RuntimeException unavailable) { say("Couldn’t open notification settings"); }
                    }).setNegativeButton("Cancel", null);
            if (saved != 0) ask.setNeutralButton("Delete reminder", (d, which) -> change(0));
            show.accept(ask.create());
            return;
        }
        long now = System.currentTimeMillis();
        ZoneId zone = ZoneId.systemDefault();
        long morning = Reminder.nextHour(9, zone, now), evening = Reminder.nextHour(19, zone, now);
        String title = saved == 0 ? "Set a reminder" : "Edit reminder";
        String when = saved == 0 ? "" : "\n" + DateFormat.getMediumDateFormat(activity).format(new Date(saved))
                + " · " + DateFormat.getTimeFormat(activity).format(new Date(saved));
        String[] choices = {"+ 1 hour", label(morning, zone, now), label(evening, zone, now), "Select date"};
        AlertDialog.Builder ask = new ChatQuestion(activity).setTitle(title + when + "\nOnly you can see this reminder")
                .setItems(choices, (d, index) -> {
                    if (index == 3) select(saved > now ? saved : now + Reminder.HOUR);
                    else if (index == 0) change(System.currentTimeMillis() + Reminder.HOUR);
                    else change(index == 1 ? morning : evening);
                }).setNegativeButton("Cancel", null);
        if (saved != 0) ask.setNeutralButton("Delete reminder", (d, which) -> change(0));
        show.accept(ask.create());
    }

    private String label(long at, ZoneId zone, long now) {
        boolean today = Instant.ofEpochMilli(now).atZone(zone).toLocalDate()
                .equals(Instant.ofEpochMilli(at).atZone(zone).toLocalDate());
        return DateFormat.getTimeFormat(activity).format(new Date(at)) + (today ? "" : " tomorrow");
    }

    private void select(long at) {
        ZoneId zone = ZoneId.systemDefault();
        java.time.ZonedDateTime chosen = Instant.ofEpochMilli(at).atZone(zone);
        DatePickerDialog date = new DatePickerDialog(activity, (view, year, month, day) -> {
            LocalDate selected = LocalDate.of(year, month + 1, day);
            TimePickerDialog time = new TimePickerDialog(activity, (clock, hour, minute) -> {
                long value = Reminder.at(selected, hour, minute, zone, System.currentTimeMillis());
                if (value == 0) {
                    say("Please select a time in the future");
                    select(at);
                } else change(value);
            }, chosen.getHour(), chosen.getMinute(), DateFormat.is24HourFormat(activity));
            LockGate.guard(time.getWindow());
            show.accept(time);
        }, chosen.getYear(), chosen.getMonthValue() - 1, chosen.getDayOfMonth());
        date.getDatePicker().setMinDate(System.currentTimeMillis());
        LockGate.guard(date.getWindow());
        show.accept(date);
    }

    private void change(long at) {
        ReminderReceiver.change(activity.getApplicationContext(), item(at),
                ok -> activity.runOnUiThread(() -> say(!ok ? "Couldn’t save this change"
                        : at == 0 ? "Reminder deleted" : "Reminder set")));
    }

    private void say(String text) {
        if (!activity.isFinishing() && !activity.isDestroyed()) Toast.makeText(activity, text, Toast.LENGTH_SHORT).show();
    }
}
