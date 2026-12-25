package m0.spike.push;

import android.app.Notification;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;

/**
 * What a ringing call would start: a foreground service of type phoneCall. It makes no call, and ends by itself. Once that
 * runs, it asks for the type microphone as well and logs whether Android allows it; it never opens the microphone.
 */
public final class CallStartService extends Service {
    private static final int NOTIFICATION = 1_000_000; // above any index
    private static final long STAYS_MS = 30_000;

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        int index = intent.getIntExtra("i", -1);
        PushReceiver.notifications(this); // makes the channel
        Notification notification = PushReceiver.notification(this, "test call " + index);
        try {
            startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL);
            PushReceiver.log(this, index, System.currentTimeMillis(), "call-started");
        } catch (RuntimeException e) {
            PushReceiver.log(this, index, System.currentTimeMillis(), "call-refused-" + e.getClass().getSimpleName());
            stopSelf(startId);
            return START_NOT_STICKY;
        }
        try {
            startForeground(NOTIFICATION, notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL | ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE);
            PushReceiver.log(this, index, System.currentTimeMillis(), "microphone-allowed");
        } catch (RuntimeException e) { // the phoneCall type stays as it was
            PushReceiver.log(this, index, System.currentTimeMillis(), "microphone-refused-" + e.getClass().getSimpleName());
        }
        new Handler(Looper.getMainLooper()).postDelayed(() -> stopSelf(startId), STAYS_MS);
        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
