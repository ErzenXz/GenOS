# Connected IPv6 UDP on ABI 19

The existing socket manager already checks handle kind, use rights, process
incarnation and immutable request identity. Reuse it for protocol 6 (UDP6)
and add call 71 (connect6), advertised by feature 8192. A separate exchange
syscall would duplicate cancellation and bypass socket readiness.

Pass the handle, high and low 64-bit words of the big-endian IPv6 address,
port and two zeros. Connect records the endpoint. Sending defers reachability
checks to the transport. IPv4 connect and UDP6 connect reject each other's
handles. The single interface supplies the link scope. Existing send, receive,
wait, status, shutdown and close apply. Use one outstanding nonempty request
and one response of 1–128 bytes. The socket queues are byte streams and can
combine writes. Empty replies fail, as they cannot signal readable bytes.
The single active transport slot is shared with IPv4. Cancellation retires
the IPv6 token before the next control transmission.

No disk migration or ABI version change. Applications requiring this path
must set the feature in their executable envelope. Roll back by removing
those applications and reverting the extension. Older images retain their
existing protocol and syscall numbers.

Host checks cover register decoding, socket family and owner rejection,
capacity, exact data and address, cancellation, timeout and reuse through
the frame pump. The validation boot also checks forged requests and process
retirement. Guest execution is pending.

For port 53 only, an all-zero address requests the current RDNSS server.
The kernel snapshots it at connect. Expiration or withdrawal prevents new
resolver connections, leaving already connected endpoints unchanged. One
validated option selects its first address. Duplicate options or malformed
lists reject the advertisement. Zero lifetime removes a matching server
anywhere in the list. DNS6.APP uses this mode by default or accepts an
explicit endpoint. It shares the shell's bounded A/AAAA codec and closes
each acquired handle on every result.
