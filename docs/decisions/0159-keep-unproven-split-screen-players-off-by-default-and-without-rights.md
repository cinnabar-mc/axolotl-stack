---
status: accepted
date: 2026-12-25
decision-makers: [the coordinator, under the project owner's rule of 0111]
---

# Keep a split-screen player whose key is not proven off by default, and never give it rights

## Context and Problem Statement

A second player of one device logs in over the first one's connection (`SubClientLogin`). Its tokens can be checked like the
first login's, but no key exchange follows. So nothing shows that the client holds the key the token names: a login that
somebody else sent, recorded on its way, can be sent again as a second player's. With it would come that player's items,
place and rights. [0111](0111-switch-exploits-off-by-default-never-allow-force-op.md), point 2, allows no such way to rights.
How do we let split screen in?

## Considered Options

- As BDS: whoever passes the checks is in
- Never
- A setting, off by default in online mode; when on, without rights and without power over proven logins

## Decision Outcome

Chosen option: the third. In every case the second login passes **every** check of a first one: signature, issuer, time,
client data signed by the key the token names, the limits of a skin, the allow list, a ban.

| | What happens to the second login |
|---|---|
| online mode, its token names the key this connection has proven | a proven identity, as strong as any first login: it joins with its account's rights, whatever `split_screen` says |
| online mode, another key, `split_screen = false` (default) | a refusal that ends this sub-client; the first player plays on |
| online mode, another key, `split_screen = true` | as BDS, with the limits below |
| offline mode | unproven, also with the same key: nothing is proven for anybody, so it may be on by default, as on BDS |

`split_screen` stands in `[server]` beside `allow_legacy_auth`, the other setting that trusts what is not proven, with this
reason in the example file.

**Limits of an unproven player, whatever is set:**

1. It never has operator rights, the console or a command block's right, and none can be given to it while it is on.
2. While its account is an operator, or has any level above the default for newcomers, the login is **refused**. It is not
   let in with less: the owner of the account would not learn why.
3. The lease of [0113](0113-lease-an-account-to-one-session.md) holds. It never displaces a player with a proven login. A
   proven login displaces it: its session ends, its record is saved, then the proven one joins.

### What could prove it

Looked for in Mojang's protocol documents, the code of ours that follows them, and the notes of public servers:

| Candidate | Finding |
|---|---|
| **The same key as the first login** | A proof. The first login's key was proven by the handshake (over NetherNet by the signed fingerprint of the connection). A token that the issuer signed for the second account **and that names this very key** can only be used by who holds it, and a recorded login of somebody else names another key. Whether a console uses one key for all its players is not known: no login of a real one is recorded |
| A second encryption handshake | The packet exists, but public servers that ran split screen with consoles send none to a sub-client, and nothing says that a client would answer |
| `Nonce` in the client data | Only for a host among players, handed out through its Xbox session; absent on servers |
| Audience of the token | The same for every server |
| `ServerAddress` in the client data | Signed, but reported missing from second logins, and no help against a login recorded on its way to this server |
| Expiry of the token | Shortens the time a recording is useful, no more |

So a second login **with the proven key of the first** is proven: the issuer gave the token to somebody signed in as that
account, for that key, and only the key's holder is on this connection. The conditions, all of them:

1. The key compared is the one of the handshake that was **completed** (or that the transport proved), never the one the
   first token merely names. Without such a proof, for example with encryption off, no second login is proven.
2. The second token passes every check of a first one: signature, issuer, audience, time.
3. Its client data are signed by that same key.
4. The lease of the account holds as for any proven login.

Everything else is unproven. When a real console's login is recorded and shows one key, split screen works
by default with nothing to trust; when it shows two, the table above stands.

### Consequences

- Good, because the default gives nobody another player's items or rights, and the first player never suffers for the second.
- Good, because the code has the distinction already (`Trust::AwaitingKeyProof` and `Trust::Authenticated` in `jolyne`).
- Bad, because with `split_screen = true` a recorded login of somebody without rights still opens that account's inventory
  while its owner is away: who recorded that login can take the items. The example file says so in plain words.
- Bad, because operators cannot play as a second player unless their key is proven.
- Bad, because until a console is recorded we do not know whether honest split screen needs the setting.
- How BDS treats an unproven second login was looked at; this decision does not rest on it.

### Confirmation

`openspec/changes/split-screen` has a requirement and scenarios for each row and limit, among them: somebody else's login
sent again, with the setting on (no rights, no displacement) and off (refused); a proven login that displaces an unproven one;
a fifth player; each leaving first.
