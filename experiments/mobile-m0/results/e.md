# Spike (e): Web Push to an Android phone

Our own sender reaches an app on Android straight through Google's push service, with standard Web Push (RFC 8291, RFC 8292),
no library of Google's messaging in the app and no gateway. That is shown on the emulator only; no phone has been asked yet.

| id | device | build | measured | n | verdict |
|---|---|---|---|---|---|
| e1 | – | – | – count | 0 | NOT MEASURED |
| e2 | – | – | – ratio | 0 | NOT MEASURED |
| e3 | – | – | – count | 0 | NOT MEASURED |

Limits this plan set itself: e2.

**The phone must run Android 11 or newer.** The app does not install on an older one, where other apps could read the folder in
which the push address lies until the computer has taken it.

**Before the phone is unplugged:**

- `--register` ended with "registered". It refuses while the app may not show notifications or use the microphone, or may use
  it only this time. The app asks for both on its screen; after the answers, `--register` is run once more.
- The computer that sends stays awake, and so does its network.

The method: `scripts/run-e.mjs --serial <the phone's> --register`, and with the same `--serial` each time `--plan 100x3h --show 5` for e1 and e2, then `--plan 1x1m --call` for e3, then
`--read`, which reports each run by itself and writes the measurements that `record.mjs` turns into rows. The schedule is the same every time.

- A push the service accepted and the phone never logged is late in e1, and endlessly late in e2. If the median of the last
  20 never came, e2 is NO-GO; if that of the first 20 never came, there is nothing to compare with and e2 stays NOT MEASURED.
- A push the service never accepted (429, a fault of the service, no answer) is tried again until the next one is due. If it is
  not accepted by then, it says nothing about the phone. e1 wants exactly 100 accepted pushes, so a single such push leaves e1
  NOT MEASURED. e2 stands while all of the first and the last 20 were accepted. With more than 5 of 100 such pushes the
  run gives neither. An address that is gone (404, 410) stops the run.
- A run that sent less than it planned gives neither e1 nor e2.
- The clocks of the phone and the computer are compared before and after a run, and the times are corrected by the mean of the two
  differences. A run without both comparisons, or with more than a second between them, gives neither e1 nor e2.
- A line of the phone's log more than a second before its push was sent, or of an earlier registration, is skipped and counted.
- `--urgency normal` is for the second try. A call is sent as `high` all the same.

## Not the verdict

### The emulator, 2026-12-25

Google sdk_gphone64_x86_64, Android 15 (API 35), x86_64, a release build. The app's id is `m0.spike.push`, and the token the sender
signs names the contact `push@example.invalid`. Google's service took both.

| | sent | accepted (201) | arrived | in deep sleep | fastest, ms | median, ms | slowest, ms |
|---|---|---|---|---|---|---|---|
| awake, over 1 min | 10 | 10 | 10 | 0 | 83 | 112.5 | 346 |
| screen off, `deviceidle force-idle`, over 2 min | 10 | 10 | 10 | 10 | 118.5 | 146.5 | 284.5 |

**These are not delivery times of a sleeping phone.** `force-idle` sets Android's own state and no more: the processor,
the network and the connection to Google stay awake, as they do not on a phone in a pocket. The time is from just before the
request to the app's receiver, on a computer's fast network. The app had been opened a minute before and was in the best standby
bucket (10, active) all the time; after hours without use it would be in a worse one.

What it does show:

- registration without a gateway, and an address at `fcm.googleapis.com`;
- decryption in the app: all 20 bodies were read, and each had the index that was sent;
- one push in each run was marked to show and posted its notification; the other pushes posted none;
- the tenth push of the second run was of kind "call". `CallStartService` was in the foreground as type `phoneCall`, with its
  notification, 2 ms after the push had arrived. Android allowed the start from the background for the reason
  `PUSH_MESSAGING`. e3 asks the same of a phone.

The connector reads the pushes with Tink, Google's open encryption library, which brings Gson and Protobuf. They are
ordinary code inside the app and talk to nobody. The Google Play services on the phone do the receiving: a phone without
them gets no push this way.

**A microphone service was refused.** After three more pushes awake and three in the forced sleep, all of which arrived, a call push
in that sleep started the `phoneCall` service again. The service then asked for the type `microphone` as well, with the
microphone permission granted, and Android refused with a `SecurityException`. The `phoneCall` service kept running. So on
Android 15, on the emulator, a push alone does not open the way to the microphone; whether a tap on the notification does was not tried.

The app is 7,900,848 bytes, not shrunk. Tink with its Protobuf is most of its classes.
