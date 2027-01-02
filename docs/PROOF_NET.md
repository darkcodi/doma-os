# Checking the shared network

This is the third [check before changing how apps start](PERMISSIONS_WITHOUT_ROOMS.md). It passed in a disposable VM on Linux 6.18.71. The two groups exchanged one loopback callback, only the allowed group reached the site and revocation ended all four connections. The ordinary build leaves `network-proof` off. Rooms stay in place.

## What to run

For a named, unprivileged check of the broker, use the selected Doma Build server.

```sh
tests/queue.sh cargo test -p doma-room-net --features network-proof --lib -- --exact \
  shared::tests::cache_and_names_belong_to_the_group \
  shared::tests::one_question_expires_without_an_answer \
  shared::tests::the_answer_covers_one_stream_until_it_ends \
  shared::tests::callback_requires_the_exact_listener_and_expires \
  shared::tests::only_the_live_callback_target_can_reply_to_the_browser \
  shared::tests::cancelled_sign_in_closes_only_its_own_callback \
  shared::diag::tests::reads_the_socket_group_and_never_ulp_info \
  shared::queue::tests::queue_preserves_kernel_identity_and_rejects_truncation
tests/queue.sh cargo build -p doma-room-net --features network-proof --example shared_net
```

The [privileged checks](PERMISSIONS_WITHOUT_ROOMS.md) describe how to run the guest with the owner's permission. Run the built `shared_net --isolated` as root **only on a disposable test machine** with a writable cgroup v2 hierarchy, BPF cgroup socket hooks, network and mount namespaces, `pidfd_getfd`, veth, IPv6, nftables with NFQUEUE, and INET_DIAG with cgroup IDs and SOCK_DESTROY for TCP and UDP. Put the system's `nft` in its trusted path. A missing facility or a timeout is a failure.

The example creates its own network and private mounts before it changes anything. Its two temporary cgroups under `/sys/fs/cgroup` are visible on the test machine. It attaches only to these new groups, using links that close when the example exits. Each client is the same fixed Rust program running as UID 65534 without capabilities. This checks how the network recognizes an existing cgroup. The separate launcher check covers package identity.

## What counts

- A cgroup socket-create program sets a different mark for each client. The output chain queues every TCP and UDP packet of the test UID, with no exemption for established connections. Unknown marks lose. The queue accepts only kernel messages.
- The clients use the normal name lookup of libc. Private mounts hide the host's nscd sockets and point libc at the local broker. The broker checks the name with the app's gate before consulting even the shared cache. It answers A and AAAA from a fresh lookup of the normalized name. The original query never goes to a name server. The test cache uses a made-up internet in a second namespace.
- Only the first client may reach `site.example`. It has to exchange data over IPv4 and IPv6, both TCP and UDP. The second tries again with a warm cache and with both IPs. The server must see just the first client. Both must miss the printer.
- The second app opens a loopback listener. The broker checks its kernel cookie and cgroup. Both directions go through the queue. The first app sends a request and gets the second app's reply. Only that pair of addresses and ports works until the deadline or revocation of either app. Neither app can start another connection to the listener.
- On revocation the broker refuses further packets and destroys the group's connected TCP and UDP sockets by cookie. The client must observe that all four connections ended. A failure to enumerate or destroy sockets is a failed check.

## Limits

This exercises the kernel path with an in-memory owner and a shared resolver fixture. It does not start the real permission service, nsncd, Firefox or Claude. For a real session, the launcher must keep cgroups and socket marks unique, protect sockets against transfer between apps, hide alternative resolver services, route permission changes to revocation and fail closed when the broker stops. Inbound listeners and permission changes during a real sign-in still need integration checks.

Multiple names seen for one IP make the broker ask about the number. After ten seconds without a fresh lookup, it also uses the number for a new connection. An encrypted lookup or a new site on an already shared address may be invisible. The broker cannot establish which website an encrypted connection actually uses.
