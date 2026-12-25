package chat.dilla.m0.push;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.widget.TextView;
import org.unifiedpush.android.connector.UnifiedPush;

/**
 * Registers with the push service for the sender whose public key it is started with:
 * am start -n m0.spike.push/chat.dilla.m0.push.RegisterActivity --es vapid <key>. Opened without one it only asks for leave to
 * show notifications. The answer goes to PushReceiver.
 */
public final class RegisterActivity extends Activity {
    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        TextView text = new TextView(this);
        text.setText("push test");
        text.setPadding(48, 240, 48, 48);
        setContentView(text);
        if (Build.VERSION.SDK_INT >= 33
            && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0);
        }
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
        UnifiedPush.register(this, "default", null, vapid);
    }
}
