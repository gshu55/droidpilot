package com.droidpilot.gestureprobe;

import android.app.Activity;
import android.os.Bundle;
import android.view.MotionEvent;
import android.view.View;
import android.widget.TextView;
import java.io.FileOutputStream;
import java.io.PrintWriter;

/** Records what Android actually delivered, including historical samples batched in MOVE. */
public final class Probe extends Activity {
    private PrintWriter events;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        try {
            events = new PrintWriter(new FileOutputStream(getFileStreamPath("events"), true), true);
        } catch (java.io.IOException e) {
            throw new IllegalStateException(e);
        }
        TextView surface = new TextView(this);
        surface.setText("DroidPilot · Gesture probe");
        surface.setGravity(android.view.Gravity.CENTER);
        surface.setOnTouchListener(this::touch);
        setContentView(surface);
    }

    private boolean touch(View view, MotionEvent e) {
        for (int i = 0; i < e.getHistorySize(); i++) {
            write(MotionEvent.ACTION_MOVE, e.getHistoricalX(i), e.getHistoricalY(i), e.getHistoricalEventTime(i));
        }
        write(e.getActionMasked(), e.getX(), e.getY(), e.getEventTime());
        return true;
    }

    private void write(int action, float x, float y, long time) {
        events.println(action + " " + Math.round(x) + " " + Math.round(y) + " " + time);
    }

    @Override public void onDestroy() {
        events.close();
        super.onDestroy();
    }
}
