# dilla desktop settings redesign (draft)

Works with server v0.5.0 (wire 10); no server update needed.

- **Settings, rearranged.** Settings has two lists and a switch at the top: **You** and the server's name. Your list is
  grouped as Account, App, Privacy & safety and Support. The server's list is grouped as Server, People, Bot and
  Moderation, with Ownership (or Leave server) last. Sign-in, Devices & sync, Voice & audio, Safety numbers, About &
  updates, Emoji & GIFs and New members have new names or new places.
- **Search in Settings.** The field above the list finds a setting by name or a related word, in both lists, and takes
  you to its row.
- **Save bar.** Text you type waits for Save in a bar over the section. A choice, such as a switch, saves at once and
  its row says "Saved". Profile no longer saves as you type: it waits for Save too.
- **Moved.** Call sounds and ringing are in Voice & audio. The push-to-talk key is set only there; Keyboard shows it.
  The Releases channel is in Bot. Leave server has its own item. The Theme row is gone.
- **Visible actions.** Rename, the member menu (Warn, Kick, Ban) and a role's move up, move down and delete are buttons
  you can see.
- **About & updates.** Shows your version, checks for updates and sets Start Dilla at login.
- **Roles.** Each group of permissions is a section you open and close, with a summary and Expand all.
- **Bot.** The capability switches are one draft: they save with Save and ask for your second factor. Disable asks you to
  confirm and nothing more. Restart shows that it is pending, then that the Bot restarted.
- **Music.** Its changes are one draft. They are locked until the Bot is ready.
- **Self-service roles.** The switches save at once. The role panel says what is missing before it posts.

## Please check

- A setting you had changed shows the same value after the update.
- Search for "ring": it takes you to the call sounds and ringing in Voice & audio.
- Rename a device by keyboard: Tab to its actions and press Enter.
- Open Roles and press Expand all.
- Change your display name: Save waits until you press it.
- In Bot, switch a capability off and press Save: it asks for your second factor. Press Restart and watch it go from
  pending to restarted.
- With the Bot not ready, open Music: its settings are locked and say why.
- In Self-service roles, switch a role on: its row says "Saved". Press Post role panel with no channel: it says what is
  missing.

Wire: 10
