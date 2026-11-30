// The native desktop app's own copy for keys whose web wording names the browser, a tab or a page reload, or does not
// hold for the desktop app (its share quality).
// The web client does not read this table (it is not spread into `en`); scripts/gen-gpui-strings.mjs puts these values in
// place of the web's when it writes clients/desktop/dilla-desktop/src/strings.rs, so a key still names one meaning in both
// clients. On the desktop the app on this computer is the device, as a browser is on the web. Each key must exist in `en`
// with the same {placeholders}; the generator refuses one that does not.
export const desktopOverrides = {
  // Start-up screens (Boot): the desktop keeps its data per instance on this device, not per site in a browser.
  'boot.error.detail': 'Error {code}. Reload to try again, or switch to another instance.',
  'boot.resetting.status': 'Clearing this device’s data',
  'boot.revoked.status': 'This device was signed out',
  'boot.revoked.detail': 'Your account no longer accepts this device. Ask the host if you did not expect this. To start over here, forget this device.',
  'boot.revoked.action': 'Forget this device',
  'boot.revoked.confirmTitle': 'Forget this device?',
  'boot.revoked.confirmBody': 'This deletes dilla’s data for this instance from this device. To use your account here again, sign in with your password and your recovery key.',
  'boot.storeLost.status': 'This device can no longer open its saved data',
  'boot.storeLost.detail': 'The key that opens dilla’s storage on this device is gone, so the account on this device cannot be used here. Resetting clears this device so you can sign up again.',
  'boot.storeLost.action': 'Reset this device',
  'boot.storeLost.confirmTitle': 'Reset this device?',
  'boot.storeLost.confirmBody': 'This deletes dilla’s data for this instance from this device. It cannot be undone.',
  'boot.storeNewer.status': 'This version of dilla is too old for the data saved on this device',
  // Search (⌘K): the index is the app's local store.
  'search.note': 'Searches messages held on this device',
  'search.empty': 'Nothing on this device matches “{query}”.',
  // Devices, sign-in and second factors: "a new browser" is "a new device".
  'devices.body': 'Every device that holds your keys.',
  'devices.thisBrowser': 'This device',
  'devices.subOwn': 'this device · active now · {id}',
  'devices.forget': 'Forget this device',
  'devices.forgetTitle': 'Forget this device?',
  'devices.forgetBody': 'This clears dilla’s data from this device and signs it out. The device stays in your account’s device list until you remove it from another device.',
  'devices.signOutTitle': 'Sign out and remove this device?',
  'devices.signOutBody': 'This device is removed from your account and its data here is cleared. You can sign in again later with your password and recovery key. Enter the key to confirm.',
  'enrol.expired': 'Adding this device took longer than 5 minutes, so the sign-in ran out. Sign in again.',
  'factor.choose.body': 'Every account on {instance} needs a second factor. Signing in on a new device then takes your password and a code from an authenticator app, or a passkey on its own.',
  'factor.choose.bodySignup': 'Required for signing in on a new device.',
  'factor.codes.notKey': 'Backup codes are not your recovery key. You still need the recovery key to add a device.',
  'factor.done.passkey': 'You can now sign in on a new device with this passkey.',
  'factor.done.totp': 'Signing in on a new device now takes your password and a code from your authenticator app.',
  'factorSettings.body': 'Password and second factors for new devices.',
  'factorSettings.removeBody': 'You can no longer sign in on a new device with it. Devices that are already set up keep working.',
  'settings.password.bodyChange': 'Signing in on a new device will ask for the new password. Devices that are already set up do not ask again.',
  'settings.password.bodySet': 'With a password you can sign in on a new device with it and your second factor.',
  // The passkey prompt is the system's, and the app on this computer is the device (Jonas, "Desktop wording").
  'factor.passkey.body': 'Your system asks where to keep the passkey: on this computer, your phone or a security key. Keep it on this computer only if no one else uses it.',
  'factorSignin.passkey.unusable': 'This device cannot use passkeys here. Use a backup code instead, or sign in from a device that can.',
  'onboarding.done.note': 'Messages sent before another device joins are not shown there.',
  'onboarding.error.network': 'The connection dropped while creating your account. Try again to finish.',
  'onboarding.error.reload': 'Try again',
  'onboarding.keys.body': 'Shown once. You need it to add another device.',
  'onboarding.keys.fileBody': 'Your dilla recovery key for {instance}. You need it to add another device to your account. Keep this file away from this computer, and delete it here once it is stored elsewhere.',
  'signin.done.body': 'This device is now one of your devices.',
  'signin.error.noBackup': 'This account has no recovery data on {instance}. It was created before recovery existed, and its first device has not been online since. Open it there first.',
  'signin.key.body': 'This device is new. Paste your recovery key to read your conversations here.',
  'signin.key.title': 'Add this device',
  'signin.key.submit': 'Add device',
  'signin.key.working': 'Adding this device to your account…',
  // The app, its window and the system in place of the page, the tab and the browser.
  'shell.banner.clientTooOld': 'This server needs a newer client. Update the app.',
  'shell.banner.commandError': 'That did not work ({code}). Try again.',
  'shell.log.empty': 'nothing here yet. Messages sent before this device joined are not shown.',
  'shell.attachment.tooLarge': 'too large to open here',
  'shell.tray.overLimitToast': 'Files over 25 MB can’t be sent',
  'media.error': 'dilla cannot play this file.',
  'media.control.backToTab': 'Back to window',
  'notify.desktop.hint': 'Only while dilla is running',
  'notify.permission.denied': 'Blocked by the system. Allow notifications for dilla in the system settings.',
  'notify.permission.unsupported': 'This system cannot show notifications.',
  'signalSettings.keyboard.body': 'Shortcuts work while the Dilla window is active.',
  // Push to talk takes any key that does not type text, alone or with modifiers (desktop polish 1, issue #162).
  'signalSettings.voice.pttHint': 'Works only while the Dilla window is active. Any key that doesn’t type text, alone or with Ctrl, Alt or Shift.',
  'settings.voice.pttPrompt': 'Press the key or keys to use. Escape cancels. It works only while the Dilla window is active.',
  'settings.voice.pttRefused': 'That key types text. Use one that doesn’t, such as F5 or Insert, or hold Ctrl or Alt with it.',
  'voice.micDenied': 'The microphone is blocked. You can listen; allow dilla to use the microphone in the system settings to talk.',
  'voice.otherTab': 'Voice is open in another dilla window.',
  'voice.why.noShare': 'not available here',
  // The share panel's quality (Jonas 2026-11-29): the desktop sends a larger screen (Retina, 5K) scaled down to 4K.
  'callStage.share.source': 'Source ≤4K',
  // Invites: the system clipboard, not the browser's.
  'invite.blocked': 'dilla could not copy the link. Press copy link to try again, or select the link and copy it yourself.',
  // The comparison's button (desktop polish 1, D11): the check box already says the blocks match, so the button says what
  // it does.
  'privacy.verify': 'Mark as verified',
};
