package chat.dilla.m0.push;

import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;

/** What a ringing call would start: a foreground service of type phoneCall. It makes no call, and ends by itself. */
public final class CallStartService extends Service {
    private static final int NOTIFICATION = 1_000_000; // above any index
    private static final long STAYS_MS = 30_000;

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        int index = intent.getIntExtra("i", -1);
        try {
            PushReceiver.notifications(this); // makes the channel
            var notification = PushReceiver.notification(this, "test call " + index);
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL);
            } else {
                startForeground(NOTIFICATION, notification);
            }
            PushReceiver.log(this, index, System.currentTimeMillis(), "call-started");
        } catch (RuntimeException e) {
            PushReceiver.log(this, index, System.currentTimeMillis(), "call-refused-" + e.getClass().getSimpleName());
            stopSelf(startId);
            return START_NOT_STICKY;
        }
        new Handler(Looper.getMainLooper()).postDelayed(() -> stopSelf(startId), STAYS_MS);
        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
