# Spike (b): what a native client costs

No phone client exists yet. It will use the Rust core through the binding, as every client does; the network, the sync and
the sign-in around the core are what is written natively, and what this spike counts. The check is `scripts/check-b.mjs`,
and the projection is `scripts/count-lines.mjs` over `v1-areas.json`, frozen on 2026-12-25 before the first line of Swift.

| id | device | build | measured | n | verdict |
|---|---|---|---|---|---|
| b1 | – | – | – count | 0 | NOT MEASURED |
| b2 | – | – | – count | 0 | NOT MEASURED |
| b3 | – | – | – count | 0 | NOT MEASURED |
| b4 | – | – | – lines | 0 | NOT MEASURED |
| b5 | – | – | – lines | 0 | NOT MEASURED |

Limits this plan set itself: b1, b2, b3.

The projection leaves out screens, calls, notification code and tests, and what is not in v1.

b4 and b5 are reported as a range, with each share of `v1-areas.json` alone a tenth higher or lower, beside the value with the
shares as set. The verdict uses the high end, which is the worst single share: the shares are independent estimates. All of
them moved at once is reported under "Not the verdict".

A client that fails before the 600 s offline are over stays NOT MEASURED, because the harness may be at fault; it is never GO.

Changed since the freeze, 2026-12-25: "watching a screen share or a camera" is not counted. It is call media, which spikes c,
d, e and f measure.

## Not the verdict

How much the shares decide, tried on invented line counts for the six covered areas (600, 1,400, 700, 1,700, 350 and 300, in
the order of the list, 5,050 together): 27,961 lines with the shares as set, 26,734 to 33,114 as the range. The compounded worst
case, every share moved at once, is 21,955 to 40,675. One share moved alone:

| share | as set | a tenth lower | a tenth higher |
|---|---|---|---|
| the running client | 0.2 | +18.4 % | −4.2 % |
| trust | 0.3 | +8.0 % | −1.9 % |
| catching up, joining, repair and sending | 0.5 | +7.4 % | −4.4 % |
| the gateway and HTTP | 0.5 | +3.9 % | −1.7 % |
| servers, channels and the timeline | 0.3 | +1.8 % | −0.9 % |
| sign in | 0.7 | +0.5 % | −0.4 % |

The running client's share moves the projection most. The spike covers 18 % of the desktop's counted lines by these shares,
so most of the number is the median ratio of the covered areas, applied to areas nobody has built.
