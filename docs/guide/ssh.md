---
title: SSH and tunnels
description: Jump hosts, port forwards, background tunnels, keys and per-host options.
---

# SSH and tunnels

Termigator runs the OpenSSH client installed on your computer. Your `~/.ssh/config`, `known_hosts` and SSH agent
work as they do on the command line.

## Jump hosts

If a host is only reachable through another one, open **Jump host and network** in the SSH editor and fill in **Jump host**
with `bastion.example.com` or `user@bastion.example.com`. Separate several hops with commas. **Jump host key**
gives the jump hosts a private key of their own.

## Port forwards

The **Port forwarding** group has the forwards that last as long as the session:

| Field | What it does | Example |
|---|---|---|
| **Local forwards** | A port on your computer leads to a target behind the host (`ssh -L`) | `8080:127.0.0.1:80` |
| **Remote forwards** | A port on the host leads back to your computer (`ssh -R`) | `9090:127.0.0.1:9090` |
| **SOCKS proxy** | A proxy that sends traffic out through the host (`ssh -D`) | `1080` |

Agent forwarding and X11 forwarding are there too. X11 needs an X server on your computer.

## Tunnels in the background

**Tools → Tunnels…** keeps forwards open without a terminal tab. The **Tunnels** icon on the toolbar lists the saved
tunnels, so you can start or stop one there. With no saved tunnel it opens the manager. In the Termigator style it also
shows how many are running.

<figure>
<img src="../images/tunnels.png" width="780" height="340" alt="The Tunnels window with one running and one stopped tunnel, both through the bastion entry">
<figcaption>Each tunnel goes through a saved SSH entry and uses its login, key and jump host.</figcaption>
</figure>

Write one forward per line: `L 15432:db-1.example.com:5432`, `R 9000:localhost:22` or `D 1080`. A tunnel can have its
own key and can start together with Termigator. All tunnels stop when Termigator quits.

## Keys

**Tools → SSH keys…** lists the keys in `~/.ssh`. From there you can generate a key, copy the public key, add a key
to the agent and install it on a host.

To use a certain key for an entry, set **SSH key** to the private key, not the `.pub` file. Only that key is then
offered to the server.

A key with a passphrase works in a terminal tab, where OpenSSH can ask for it. Files, tunnels and gateways run in
the background and cannot ask, so add the key to your SSH agent first.

## Session options

Open **Session** for these options:

- **Remote command** runs one command instead of a shell.
- **Startup commands** are typed for you after login, one per line. The shell stays open.
- **Use mosh (mobile shell) instead of ssh** survives network changes. It needs mosh on both ends, cannot use a saved
  password, and does not keep port forwards open.

In **Jump host and network**, **Host key checking** changes how strictly new and changed host keys are treated for
this entry, **Compress traffic** helps on slow links, and **Keepalive** can be switched off for servers that dislike it.
In **Appearance**, **Terminal font** and **Color scheme** give one host its own look.

## Network tools

**Tools → Network tools** runs ping, trace route, a DNS lookup, a port check and a scan of common ports against the
selected host. The port scan is not available on Windows.

## One login for everything

On Linux and macOS the terminal, Files and transfers share one authenticated connection to a host (OpenSSH's
ControlMaster). It stays open for 60 seconds after its last use. OpenSSH on Windows does not support this, so Files
and the [resource footer](resource-footer.md) log in separately there.

The [container list](containers.md) uses the shared connection on Linux and macOS, and the footer's connection on Windows.
