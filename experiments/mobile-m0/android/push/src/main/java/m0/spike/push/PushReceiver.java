package m0.spike.push;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.usage.UsageStatsManager;
import android.content.Context;
import android.content.Intent;
import android.os.PowerManager;
import java.io.File;
import java.io.FileWriter;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import org.json.JSONException;
import org.json.JSONObject;
import org.unifiedpush.android.connector.FailedReason;
import org.unifiedpush.android.connector.MessagingReceiver;
import org.unifiedpush.android.connector.data.PublicKeySet;
import org.unifiedpush.android.connector.data.PushEndpoint;
import org.unifiedpush.android.connector.data.PushMessage;

/**
 * Takes the pushes, decrypted by the connector, and writes one line for each into arrivals.csv in the app's external folder,
 * where adb can read it and other apps cannot: number of the registration, index, time of arrival in ms, deep sleep or not,
 * standby bucket, what. The push address goes into a file there too, which scripts/run-e.mjs takes away. Nothing goes to
 * logcat.
 */
public final class PushReceiver extends MessagingReceiver {
    static final String CHANNEL = "tests";

    @Override
    public void onMessage(Context context, PushMessage message, String instance) {
        long at = System.currentTimeMillis();
        if (!message.getDecrypted()) {
            log(context, 0, -1, at, "not-decrypted");
            return;
        }
        int registration;
        int index;
        String kind;
        boolean show;
        try {
            JSONObject body = new JSONObject(new String(message.getContent(), StandardCharsets.UTF_8));
            registration = body.getInt("r");
            index = body.getInt("i");
            kind = body.getString("kind").equals("call") ? "call" : "push";
            show = body.getBoolean("show");
        } catch (JSONException e) {
            log(context, 0, -1, at, "not-understood");
            return;
        }
        log(context, registration, index, at, kind);
        if (kind.equals("call")) {
            try {
                context.startForegroundService(
                    new Intent(context, CallStartService.class).putExtra("r", registration).putExtra("i", index));
            } catch (RuntimeException e) { // ForegroundServiceStartNotAllowedException, a class only from Android 12 on
                log(context, registration, index, System.currentTimeMillis(), "call-refused-" + e.getClass().getSimpleName());
            }
        } else if (show) {
            notifications(context).notify(index, notification(context, "test " + index));
        }
    }

    @Override
    public void onNewEndpoint(Context context, PushEndpoint endpoint, String instance) {
        PublicKeySet keys = endpoint.getPubKeySet();
        if (keys == null) {
            write(context, "registration.txt", "NO_KEYS", false);
            return;
        }
        write(context, "arrivals.csv", "", true); // From now on a missing log is a fault, and not an evening without a push.
        try {
            write(context, "address.part", new JSONObject().put("endpoint", endpoint.getUrl())
                .put("p256dh", keys.getPubKey()).put("auth", keys.getAuth()).toString(), false);
        } catch (JSONException e) {
            throw new IllegalStateException("no JSON"); // without its cause, which may quote the address
        }
        File folder = context.getExternalFilesDir(null);
        if (!new File(folder, "address.part").renameTo(new File(folder, "address.json"))) {
            write(context, "registration.txt", "NOT_WRITTEN", false);
        }
    }

    @Override
    public void onRegistrationFailed(Context context, FailedReason reason, String instance) {
        write(context, "registration.txt", reason.name(), false);
    }

    @Override
    public void onTempUnavailable(Context context, String instance) {
        write(context, "registration.txt", "TEMP_UNAVAILABLE", false);
    }

    @Override
    public void onUnregistered(Context context, String instance) {
        write(context, "registration.txt", "UNREGISTERED", false);
    }

    static void log(Context context, int registration, int index, long at, String what) {
        boolean idle = context.getSystemService(PowerManager.class).isDeviceIdleMode();
        int bucket = context.getSystemService(UsageStatsManager.class).getAppStandbyBucket();
        write(context, "arrivals.csv", registration + "," + index + "," + at + "," + idle + "," + bucket + "," + what + "\n", true);
    }

    static NotificationManager notifications(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(CHANNEL, "tests", NotificationManager.IMPORTANCE_HIGH));
        return manager;
    }

    static Notification notification(Context context, String title) {
        return new Notification.Builder(context, CHANNEL).setSmallIcon(android.R.drawable.ic_dialog_info).setContentTitle(title).build();
    }

    // The receiver and the service run on the app's one main thread, so no two writes meet.
    static void write(Context context, String name, String text, boolean append) {
        try (FileWriter file = new FileWriter(new File(context.getExternalFilesDir(null), name), append)) {
            file.write(text);
        } catch (IOException e) {
            throw new IllegalStateException("a file of the test could not be written: " + name);
        }
    }
}
