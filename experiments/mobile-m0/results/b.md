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

b4 and b5 are reported as a range, with every share of `v1-areas.json` a tenth higher and a tenth lower at once, and the
value with the shares as set. The verdict uses the high end.

## Not the verdict

How much the shares decide, tried on invented line counts for the six covered areas (600, 1,400, 700, 1,700, 350 and 300, in
the order of the list, 5,050 together): 28,043 lines with the shares as set, 22,020 to 40,792 as the range. One share moved
alone:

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
