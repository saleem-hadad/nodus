# Nodus on your iPhone and iPad

Nodus on iPhone and iPad reaches the same machines as the app on your Mac: your Mac's own projects, and the projects on each [Nodus server](server.md) your Mac is signed in to. The phone talks to each machine directly, over Tailscale. Every behavior is in [spec 27](specs/27-mobile.md), and the order it's built in is [its plan](specs/27-mobile-plan.md).

## What you need

- **Nodus on your Mac**, with **Settings → Phones**. That's where pairing starts.
- **Tailscale on your Mac and on your phone**, signed in as the same person. The phone reaches your Mac and your servers only on your tailnet. Your Mac answers your phone only when the phone's Tailscale user is the Mac's own, so a phone signed in as someone else is turned away even with a good code.
- iOS 18 or later.

## Tailscale on the phone

1. Install [Tailscale from the App Store](https://apps.apple.com/app/tailscale/id1470499037).
2. Open it and sign in with the same account you use on your Mac (the same Google, Microsoft, GitHub or other login).
3. Allow the VPN configuration when iOS asks, and switch Tailscale on.

Your Mac and your servers should now be in Tailscale's list of machines on the phone. Tailscale has to stay on whenever you use Nodus on the phone. When the phone can't reach any of your machines, Nodus says **Turn on Tailscale on this phone**, with **Open Tailscale**.

## Pairing

1. On your Mac: **Settings → Phones → Pair a Phone…**. A QR code shows. Under it, Nodus says which machines it pairs with: this Mac and the servers you're signed in to. A server that's offline, or too old to pair phones, is named under the code with the reason.
2. On your phone: point the Camera at the code, and tap the Nodus link that appears. Nodus opens and pairs with each machine at once, and lists each one as it goes: **Pairing…**, **Paired**, or why not. In Nodus itself, **Scan Code** does the same.
3. Tap **Done** once one machine is paired. The others go on pairing.

A phone without a camera, such as the simulator, takes the link as text: **Paste Link**.

- **The code works once, for 10 minutes.** For another phone, or after 10 minutes, show a new one on the Mac.
- **Nothing reachable?** If no machine answers, check that Tailscale is on, on the phone, as the same person as on your Mac, then tap **Try Again**. The code stays good for its 10 minutes.
- **Just paired.** The Mac shows which phone just paired, with **Remove**. If it isn't yours (someone photographed the code), remove it there at once. Each server lists the phone with your other devices, in Settings → Servers → Devices.
- **Pairing again** with a machine the phone already has replaces its token. On a server, the old device is signed out first.

## What the phone keeps

- **Tokens.** Each machine gives the phone a token of its own. It's kept in the iOS Keychain, readable after the phone's first unlock, and only on this phone: it isn't in backups, and it doesn't move to a new phone. A phone restored from a backup pairs again.
- **The last of each machine.** The phone keeps what it last read from each machine on disk: for now, its projects and their counts. When a machine can't be reached, its projects still open, read-only.

## Machines in Settings

The gear on the projects list opens Settings. It lists each paired machine with **Mac** or **Server**, its address and when it last connected.

- **Remove** forgets the machine and its token on this phone. On a server the phone can reach, it also signs this phone out there.
- A Mac keeps its own list of phones. To stop a phone reaching your Mac, remove it on the Mac too: **Settings → Phones**, **Remove**. Then the phone says **It turned this phone down. Pair it again.**

## A board's call

A server's boards each have a call, as on the Mac. A Mac's own boards don't.

- While people are in a board's call, its project shows **Call on this board** with who's in and **Join**. When nobody's in it, the phone button at the top of the project starts it.
- **Join** asks for the microphone the first time, and you come in muted. Once you're in, the call's bar sits at the top of every screen: who's in, where the sound plays, **Mute** and **Leave**. Someone dimmed has another board open.
- The call goes on with the phone locked or Nodus in the background. A phone call pauses it, and it comes back when that ends.
- You're in a call on one device at a time: joining on your Mac takes the phone out, and the bar says **You joined from another device.**
- Without the microphone you can still listen. The bar says **Allow the microphone for Nodus in Settings.**

## When a machine can't be reached

- **Asleep · last seen 14:02** is a Mac that doesn't answer: asleep, shut down, or Nodus isn't running on it. Nothing keeps your Mac awake for the phone.
- **Can’t be reached · last seen 14:02** is a server that doesn't answer.
- Their projects stay listed as they last were, dimmed, and open from what the phone last read, under **Read-only · last seen 14:02**.
- The phone keeps trying, at least every 30 seconds, and once the machine answers again, everything comes back live by itself.

## The tailnet policy

The phone needs to reach:

| What | Where | Port |
|---|---|---|
| Your Mac | your own device | `tcp:7421` |
| Each server | `tag:nodus` | `tcp:7420` |
| A call's audio on a server | `tag:nodus` | `udp:7420` |

The policy in [Running a Nodus server](server.md#the-tailscale-policy) already allows all three. Its first grant lets members' devices, phones included, reach `tag:nodus` on `tcp:7420` and `udp:7420`. Its second, `autogroup:self`, lets each member's phone reach their own Mac on any port:

```jsonc
"grants": [
  { "src": ["autogroup:member"], "dst": ["tag:nodus"], "ip": ["tcp:22", "tcp:7420", "udp:7420", "tcp:8100-8999"] },
  { "src": ["autogroup:member"], "dst": ["autogroup:self"], "ip": ["*"] }
]
```

- If you narrowed the second grant, make sure it still lets your phone reach your Mac on `tcp:7421`.
- Without `udp:7420`, a call's audio falls back to the server's TCP port. It still works, with more lag on a patchy network.
- A tailnet with no policy of its own lets everything reach everything, the phone included.

## Your Mac's side

While a phone is paired, or the pairing code is up, the Mac app listens for phones on its Tailscale address, port 7421. It never listens on your Wi-Fi or any other network. It takes only paired phones' tokens, from your own Tailscale user, and answers only for the Mac's own projects: the phone reaches your servers' projects on the servers themselves. When the last phone is removed, the Mac stops listening.

If Tailscale isn't running on the Mac, Settings → Phones says so, and the code pairs the phone with your servers only.
