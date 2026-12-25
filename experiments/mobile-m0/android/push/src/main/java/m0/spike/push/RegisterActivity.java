package m0.spike.push;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import org.unifiedpush.android.connector.UnifiedPush;

/**
 * Registers with the push service for the sender whose public key it is started with:
 * am start -n m0.spike.push/.RegisterActivity --es vapid <key>. Only adb may start it. It also asks for leave to
 * show notifications and, for CallStartService, to use the microphone. The answer goes to PushReceiver.
 */
public final class RegisterActivity extends Activity {
    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        TextView text = new TextView(this);
        text.setText("push test");
        text.setPadding(48, 240, 48, 48);
        setContentView(text);
        List<String> missing = new ArrayList<>();
        if (Build.VERSION.SDK_INT >= 33) missing.add(Manifest.permission.POST_NOTIFICATIONS);
        missing.add(Manifest.permission.RECORD_AUDIO);
        missing.removeIf(p -> checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED);
        if (!missing.isEmpty()) requestPermissions(missing.toArray(new String[0]), 0);
        register(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        register(intent);
    }

    private void register(Intent intent) {
        String vapid = intent.getStringExtra("vapid");
        if (vapid == null) return;
        UnifiedPush.saveDistributor(this, getPackageName()); // the one inside this app, never another app's
        try {
            UnifiedPush.register(this, "default", null, vapid);
        } catch (Exception e) { // VapidNotValidException, which its Java signature does not name
            PushReceiver.write(this, "registration.txt", e.getClass().getSimpleName(), false);
        }
    }
}
