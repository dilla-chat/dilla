# Flow 21: seasonal sounds

The copy of seasonal sounds (spec `docs/superpowers/specs/2026-12-18-seasonal-sounds-design.md`, S11; plan
`docs/superpowers/plans/2026-12-18-seasonal-sounds.md`). Every key lives in `clients/desktop/strings/seasonal.ts` under
the prefix `seasonal.`, and `strings.flow21.test.ts` holds this list to that file byte for byte.

## What happens

- **The sounds.** On a holiday, the four call sounds (someone joins, someone leaves, a share starts, a camera turns on)
  play that holiday's version. Every other day they play the default set. Nothing else changes: not who hears a cue,
  not the ring, not the soundboard, not the share-off and camera-off sounds.
- **The switch.** Voice & audio › Sounds has a "Seasonal sounds" switch. Turning it off lasts one holiday: its hint
  then says when it comes back ("Off for this holiday. On again from 7 Jan."), and on that day it is on again by
  itself. Turned off between holidays, it skips the next one. Winter counts as a holiday for the switch, so turning
  sounds off in December lasts until 6 January.
- **The toast.** The first time the person is at Dilla during a holiday (the window is active and they are here), a
  silent toast says so, "Christmas sounds are on until 26 Dec." or "April Fools’ sounds are on today.", with
  **Turn off**. It shows once per holiday, on one device; a holiday missed while away is not toasted later. It never
  shows once the switch is already off. "Call sounds" off gates the sounds half only.
  The toast is shared with seasonal effects and names what is on: "Christmas sounds and effects are on until 26 Dec.",
  "Christmas effects are on until 26 Dec." (effects only: "Call sounds" off), or, for winter, which has no sounds,
  "It snows in Dilla until 6 January." Turn off switches off each half that was on, and says so: "Christmas sounds and
  effects are off until 7 Jan." or "Snow is off until 7 Jan." Under Reduce motion the effects half is left out, and
  the winter toast waits until Reduce motion is off.
- **Dates** are the local date, and every window is inclusive. `{date}` is the day and short month, "26 Dec". The
  toast's "on until" is the window's last day; "off until" and "On again from" are the first day back.

### The windows

Highest priority first: Dilla’s birthday, then the single-day holidays, then the multi-day ones, then winter.

| Holiday | Window | Toast |
|---|---|---|
| Dilla’s birthday | 23 Sep | today |
| Valentine’s Day | 14 Feb | today |
| April Fools’ | 1 Apr | today |
| Walpurgis Night | 30 Apr | today |
| Halloween | 31 Oct | today |
| Lucia | 13 Dec | today |
| New Year | 31 Dec – 1 Jan | until |
| Easter | Good Friday – Easter Monday | until |
| Midsummer | Midsummer Eve (the Friday of 19–25 Jun) and the day after | until |
| Christmas | 24 – 26 Dec | until |
| Winter | 1 Dec – 6 Jan | (effects only, no sound set) |

## Copy

- `seasonal.row.label='Seasonal sounds'`
- `seasonal.row.hint='Holiday versions of the call sounds on a few days a year. Turning them off lasts one holiday.'`
- `seasonal.row.hintOffNow='Off for this holiday. On again from {date}.'`
- `seasonal.row.hintOffNext='Off for the next holiday. On again from {date}.'`
- `seasonal.toast.until='{theme} sounds are on until {date}.'`
- `seasonal.toast.today='{theme} sounds are on today.'`
- `seasonal.toast.bothUntil='{theme} sounds and effects are on until {date}.'`
- `seasonal.toast.bothToday='{theme} sounds and effects are on today.'`
- `seasonal.toast.effectsUntil='{theme} effects are on until {date}.'`
- `seasonal.toast.effectsToday='{theme} effects are on today.'`
- `seasonal.toast.winter='It snows in Dilla until 6 January.'`
- `seasonal.toast.turnOff='Turn off'`
- `seasonal.toast.turnedOff='{theme} sounds are off until {date}.'`
- `seasonal.toast.bothTurnedOff='{theme} sounds and effects are off until {date}.'`
- `seasonal.toast.effectsTurnedOff='{theme} effects are off until {date}.'`
- `seasonal.toast.winterTurnedOff='Snow is off until {date}.'`
- `seasonal.toast.turnOffFailed='Seasonal sounds could not be turned off. Try again in Voice & audio.'`
- `seasonal.theme.newYear='New Year'`
- `seasonal.theme.valentines='Valentine’s Day'`
- `seasonal.theme.aprilFools='April Fools’'`
- `seasonal.theme.easter='Easter'`
- `seasonal.theme.walpurgisNight='Walpurgis Night'`
- `seasonal.theme.midsummer='Midsummer'`
- `seasonal.theme.halloween='Halloween'`
- `seasonal.theme.lucia='Lucia'`
- `seasonal.theme.christmas='Christmas'`
- `seasonal.theme.birthday='Dilla’s birthday'`
- `seasonal.theme.winter='Winter'`
