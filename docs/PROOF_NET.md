# Checking the shared network

This is the third [check before changing how apps start](PERMISSIONS_WITHOUT_ROOMS.md). It passed in a disposable VM on Linux 6.18.71. The two groups exchanged one loopback callback, only the allowed group reached the site and revocation ended all four connections. The ordinary build leaves `network-proof` off. Rooms stay in place.

## What to run

For a named, unprivileged check of the broker, use the selected Doma Build server.

```sh
tests/queue.sh cargo test -p doma-room-net --features network-proof --lib -- --exact \
  shared::tests::cache_and_names_belong_to_the_group \
  shared::tests::one_question_expires_without_an_answer \
  shared::tests::one_group_can_leave_while_the_other_keeps_its_route \
  shared::tests::departing_target_closes_the_return_path_including_old_snapshots \
  shared::tests::the_answer_covers_one_stream_until_it_ends \
  shared::tests::callback_requires_the_exact_listener_and_expires \
  shared::tests::only_the_live_callback_target_can_reply_to_the_browser \
  shared::tests::cancelled_sign_in_closes_only_its_own_callback \
  shared::diag::tests::reads_the_socket_group_and_never_ulp_info \
  shared::queue::tests::queue_preserves_kernel_identity_and_rejects_truncation
tests/queue.sh cargo build -p doma-room-net --features network-proof --example shared_net
tests/queue.sh cargo test -p doma-room --features managed-proof --lib -- --exact \
  managed::network::tests::one_exclusive_batch_queues_only_the_protected_group \
  managed::network::tests::never_adopt_a_previous_ancestor_or_an_untrusted_helper \
  managed::network::tests::system_lookup_can_only_ask_for_the_exact_approved_name \
  managed::marks::tests::broker_restart_and_exhaustion_never_recycle_a_mark \
  managed::pair::tests::the_queue_needs_distinct_marks_and_a_separate_browser
tests/queue.sh cargo test -p doma-room --features managed-proof --example managed -- --exact \
  kernel::denied_name_never_reaches_the_offline_resolver
tests/queue.sh cargo test -p doma-launch-proof --lib -- --exact \
  launch::tests::only_ordinary_clients_can_enable_ipv4_dns_errors_without_changing_the_mark
```

The [privileged checks](PERMISSIONS_WITHOUT_ROOMS.md) describe how to run the guest with the owner's permission. Run the built `shared_net --isolated` as root **only on a disposable test machine** with a writable cgroup v2 hierarchy, BPF cgroup socket hooks, network and mount namespaces, `pidfd_getfd`, veth, IPv6, nftables with NFQUEUE, and INET_DIAG with cgroup IDs and SOCK_DESTROY for TCP and UDP. Put the system's `nft` in its trusted path. A missing facility or a timeout is a failure.

The example creates its own network and private mounts before it changes anything. Its two temporary cgroups under `/sys/fs/cgroup` are visible on the test machine. It attaches only to these new groups, using links that close when the example exits. Each client is the same fixed Rust program running as UID 65534 without capabilities. This checks how the network recognizes an existing cgroup. The separate launcher check covers package identity.

## What counts

- A cgroup socket-create program sets a different mark for each client. The output chain queues every TCP and UDP packet of the test UID, with no exemption for established connections. Unknown marks lose. The queue accepts only kernel messages.
- The clients use the normal name lookup of libc. Private mounts hide the host's nscd sockets and point libc at the local broker. The broker checks the name with the app's gate before consulting even the shared cache. It answers A and AAAA from a fresh lookup of the normalized name. The original query never goes to a name server. The test cache uses a made-up internet in a second namespace.
- Only the first client may reach `site.example`. It has to exchange data over IPv4 and IPv6, both TCP and UDP. The second tries again with a warm cache and with both IPs. The server must see just the first client. Both must miss the printer.
- The second app opens a loopback listener. The broker checks its kernel cookie and cgroup. Both directions go through the queue. The first app sends a request and gets the second app's reply. Only that pair of addresses and ports works until the deadline or revocation of either app. Neither app can start another connection to the listener.
- On revocation the broker refuses further packets and destroys the group's connected TCP and UDP sockets by cookie. The client must observe that all four connections ended. A failure to enumerate or destroy sockets is a failed check.

## Successive launches on one queue

Before the first launch the [trusted launcher](../services/room/src/managed/network.rs)
creates the protected `doma-managed` cgroup. One transaction creates the
`inet managed` table and its output chain. An existing group or table
stops setup. The rules send TCP and UDP from sockets under that ancestor
to queue 1043 and drop other traffic from it. Losing the queue blocks
those sockets. Unrelated processes of the same user keep their own network.

For a boot service, `network::install` uses the system’s
[`managed-nft`](../nix/modules/rooms.nix). Its `Installed::during` binds the
queue and local resolver before accepting launches. Only after the app’s
gate approves a name does the broker give the system resolver that exact
name with a final dot, so it cannot add a search suffix. No boot service
or desktop route enables this yet.

The [managed guest](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest)
uses the same installation in a new network namespace, with its own
`/opt/proof/nft`, loopback and an offline resolver. The guest requires
`nft_socket`. There is no fallback if the rule fails.

The [worker](../services/room/examples/managed/worker.rs) checks both
libc’s IPv4 `getaddrinfo` and a direct UDP query. The guest has no nscd
socket, hosts file or resolver configuration. Libc defaults to loopback.
The offline resolver must see `libc.example` and `site.example` only.
The gate must refuse `deny.example` before it reaches the resolver.
Libc must report `EAI_NONAME`. A timeout fails the check.

Glibc 2.44 requests `IP_RECVERR` before connecting the DNS socket.
The ordinary [worker filter](../crates/launch-proof/src/launch.rs)
allows just that IPv4 option with an integer length. Changing the socket
mark is still forbidden. The signed guest keeps its existing filter.

The [launcher](../services/room/src/managed/marks.rs) allocates each
socket mark once per boot. It locks a root-owned file under
`/run/doma-launch` and increases its length before attaching the program.
An unused number after a failure stays spent. If the numbers run out,
the next launch fails. Keep this file and the protected ancestor until
shutdown, even if the launcher restarts.

[`Queue::during`](../crates/room-net/src/shared/queue.rs) holds the
packet queue and resolver socket while the launcher adds and removes
[registrations](../crates/room-net/src/shared/routes.rs). Leaving ends
the launch’s decisions and closes return paths to its group. A waiting
answer still refers to the old launch. Other launches retain their own
answers. Named tests checked a late reply, a replacement group, an
unaffected peer, repeated marks, broker restart and exhaustion.

The default `managed` case passed at `cd16807fe` in 25.528 seconds,
including the Nix shell, boot and shutdown. With the queue unbound,
a socket outside the managed groups delivered a loopback datagram for
the same user. Both successive
[sign-in pairs](PROOF_WORKFLOWS.md#two-verified-workers-on-one-queue)
then used one queue, one resolver socket and the same network namespace.
Run this check alone with the owner's permission.

## Limits

The separate `shared_net` guest uses an in-memory owner and a shared resolver fixture. The managed guest uses the permission service. Neither exercises the installed session with nsncd, Firefox and Claude. Inbound listeners, alternative resolver services and permission changes during a real sign-in still need integration checks.

Multiple names seen for one IP make the broker ask about the number. After ten seconds without a fresh lookup, it also uses the number for a new connection. An encrypted lookup or a new site on an already shared address may be invisible. The broker cannot establish which website an encrypted connection actually uses.
