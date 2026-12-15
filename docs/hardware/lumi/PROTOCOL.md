# ROLI Blocks / LUMI Keys host protocol (as implemented by blocksd 0.8.0)

Source: https://github.com/hyperb1iss/blocksd (ISC). Clone at ./repo. Python refs:
`src/blocksd/protocol/{constants,packing,checksum,builder,data_change,remote_heap,decoder,serial}.py`,
`src/blocksd/topology/device_group.py` (lifecycle), `src/blocksd/littlefoot/{keys,lifecycle,assembler}.py` (LUMI renderer),
`src/blocksd/led/program.py` (readiness challenge). Docs: `docs/protocol/*.md`, `docs/architecture/littlefoot.md`.
Licence: ISC, file `repo/LICENSE` ("Copyright (c) 2025-2026 hyperb1iss (Stefanie Jane)"). The protocol itself derives from ROLI's
BLOCKS SDK (roli_*.h); blocksd ports are labelled as such in docstrings. Reproduce the ISC notice if you copy code/constants.

Transport: USB-MIDI (class compliant) SysEx on the port named like "... LUMI ..." / "... BLOCK ..." (regex `\b(BLOCK|LUMI|ROLI Piano M)\b`, case-insens.).
In/out ports are paired by name. Many MIDI libs drop SysEx by default: enable it. Bluetooth is NOT supported/tested by blocksd.

## 1. Framing

Host->device (and device->host) SysEx:

    F0 00 21 10 77 <idx> <payload 7-bit bytes...> <checksum> F7

* `idx` byte: bits 0-5 = topology index of target/source (63 = broadcast, master = 0); bit 6 = direction (host->device: 0; device->host: 1, e.g. 0x40 for master). Host writes `idx & 0x3F`. Receiver uses `idx & 0x3F`.
* Payload: bit stream, values written LSB-first, 7 usable bits per byte (bit 7 always 0). A value of N bits fills the low bits of the current byte first, spilling the high bits into the low bits of the next. Final partial byte is emitted as-is (unused high bits zero). Example: 7-bit msgtype 1 then 9-bit cmd 0 -> `01 00 00`.
* Checksum over payload bytes only (not idx): `c = len(payload) & 0xFF; for b in payload: c = (c + (c*2 + b)) & 0xFF; return c & 0x7F`.
* Max host packet: blocksd budgets 200 bytes total on the wire (6 header + 194 payload-writer incl. checksum/F7 reservation).
* Host->device payloads have NO timestamp and NO protocol-version field. Device->host payloads start with a 32-bit packet timestamp, then one or more messages (7-bit type; type 0 ends; unknown type aborts parsing). Reject if header/F7/checksum wrong.
* Serial dump (separate product byte 0x78): request `F0 00 21 10 78 3F F7`; response starts `F0 00 21 10 78`; find ASCII `48:B6:20:` (MAC prefix), serial = the 16 ASCII chars starting 17 bytes after the start of that MAC string. Serial prefix: `LKB` = LUMI Keys, `LPB/LPM` Lightpad, `SBB` Seaboard...

## 2. Host -> device messages (all begin with 7-bit message type)

| type | name | body |
|---|---|---|
| 0x01 | deviceCommand | 9-bit cmd: 0 beginAPIMode, 1 requestTopology, 2 endAPIMode, 3 ping, 4 debugMode, 5 saveProgramAsDefault |
| 0x02 | sharedDataChange | 16-bit packetIndex (counter used by ACK; effectively 10-bit, masked & 0x3FF), then data-change commands |
| 0x03 | programEvent | 3 x 32-bit ints (-> program's `handleMessage(int,int,int)`) |
| 0x10 | configMessage | 4-bit cfgcmd; set(0): 8-bit item + 32-bit value; request(1): 32-bit 0 + 8-bit item; requestUserSync(3); requestFactorySync(2): no body |
| 0x11 | factoryReset | none (blocksd never sends) |
| 0x12 | blockReset | none (never sent) |
| 0x20 | setName | 7-bit len + 7-bit chars |
| 0x04 | firmwareUpdatePacket | not used |

Data-change commands (inside 0x02), each 3-bit id then:
* 0 endOfPacket (more packets follow, same transfer); 1 endOfChanges (last packet)
* 2 skipBytesFew: 4-bit n (1..15); 3 skipBytesMany: 8-bit n (1..255)
* 4 setSequenceOfBytes: repeat {8-bit value, 1-bit "continues"} (continue=0 on last)
* 5 setFewBytesWithValue: 4-bit n + 8-bit value; 6 setFewBytesWithLastValue: 4-bit n (value = last byte value written in this packet); 7 setManyBytesWithValue: 8-bit n + 8-bit value
Heap offset cursor starts at 0 each *transfer* and advances with every skip/set; each packet continues from where the previous ended; endOfChanges finishes the transfer (next packet starts again at offset 0).
Diff algorithm (blocksd, `data_change.py`/`remote_heap.py`): compare expected-device-state vs target heap; regions skip/set; coalesce [set,skip,set] if total <32 bytes; trailing skip dropped; in set regions, runs >=3 identical bytes (or remaining <=3) -> repeated cmds, else sequence (stops before a run of 3). A simpler Rust encoder is legal (e.g. just sequences/runs, skip-less full writes) as long as semantics are respected.
Unknown device state is treated as "differs" so the first upload writes the WHOLE heap (7200 B: program, 0-run rest): for LUMI that is just 2 packets (golden.txt).

Heap/ACK reliability (`remote_heap.py`): packet index = 0 for the first packet if no ACK ever seen; once any packetACK counter N has been seen, next packet index = (N+1)&0x3FF (the device-wide host packet counter is advanced by pings/other acked packets, so seed from the latest ACK). Max in-flight payload 200 bytes; do not send more until ACKs arrive; retransmit oldest un-ACKed packet after 250 ms; an ACK for the in-flight index N confirms all <= N; an ACK matching no in-flight packet (and != last seen) => assume heap state lost: mark device state unknown and restart (full re-upload). Heap size: 7200 for pad/LUMI/Seaboard (3000 for control blocks); stack extra 800.

## 3. Device -> host

Header as above, payload: 32-bit timestamp, then messages:
* 0x01 deviceTopology / 0x04 topologyExtend: 8-bit protocolVersion (must be <=1), 7-bit nDevices, 8-bit nConnections; per device: 16x7-bit serial chars (strip NULs), 7-bit topologyIndex, 5-bit battery (0..31), 1-bit charging; per connection: 7-bit dev1, 5-bit port1, 7-bit dev2, 5-bit port2. If nDevices<6 and nConnections<24 the topology is complete (else more Extend packets until 0x05). 0x05 topologyEnd: 8-bit version.
* 0x02 packetACK: 10-bit counter. Sent in reply to pings, begin/end API, and heap packets. Any ACK from index i marks device i API-connected.
* 0x06 deviceVersion: 7-bit topology index, 7-bit len, len x 7-bit chars (firmware string "1.3.9"); 0x07 deviceName same layout.
* 0x28 programEvent: 3 x 32-bit ints (from program `sendMessageToHost`). Timestamp = packet timestamp.
* 0x10-0x15 touch (5-bit tsOffset,5-bit touchIdx,12 x,12 y,8 z [+ 8 vx,8 vy,8 vz for 0x13-0x15]); 0x20/0x21 button down/up (5-bit tsOffset, 12-bit button id; LUMI: 0 mode,1 down,2 up); 0x18 config (4-bit cmd; 4=updateConfig: 8 item,32 val,32 min,32 max (signed); 0=set: 8 item,32 val; 7 factorySyncEnd; 9 factorySyncReset); 0x30 log (7-bit chars to end).
* Key/note events: LUMI keys are plain MIDI (notes) on the same USB-MIDI port; the SysEx protocol only reports the 3 buttons. blocksd does not touch note data.
* Leaving API mode: there is NO explicit message. Device reverts to basic MIDI if no ping within 5 s (firmware). Host detects via no ACK for 6 s (API_PING_TIMEOUT) -> drop device, re-request topology.

## 4. Handshake / lifecycle (device_group.py)

Lifecycle tick every 200 ms.
1. Send serial request `F0 00 21 10 78 3F F7`, retry every 300 ms, give up after 5 s (serial is optional; proceed). AND send requestTopology (idx 0) immediately.
2. Topology: re-request every 1 s only if none received in 30 s, max 4 requests; fail if none and no devices. Valid topology needs >=1 device and connections >= devices-1 else re-request.
3. For each device in topology not yet API-connected: (once per device per session, first time only) send endAPIMode(idx), then beginAPIMode(idx); beginAPIMode is re-sent on every 200 ms tick until an ACK/any message from that idx arrives (which registers it API-connected). Never re-send endAPIMode later (visible LED reset).
4. After first ACK: request factory config sync (config cmd 2) to learn ranges; heap object created; **the factory program is left running until the first LED frame**.
5. Pings: `deviceCommand ping` to each API-connected idx. Interval measured from last SEND: master (idx 0, USB) 400 ms, DNA-attached blocks 1666 ms. Firmware timeout 5 s; host declares dead at 6 s without any ACK/touch/button/config message from that idx.
6. Topology re-request is scheduled (counter reset) whenever a message with an unknown idx arrives or a device times out.
7. LED renderer startup (first frame for a LUMI whose firmware >= 1.3.0 [parsed from deviceVersion, must be 3 numeric parts]):
   a. heap target = zeros(7200) then program bytes at offset 0; push via sharedDataChange; pixel area (offset len(program)..+48) stays zero.
   b. Wait until heap not dirty and 0 packets in flight (all ACKed).
   c. Send programEvent (0x424C4544, 2, nonce) [nonce random 1..0x7FFFFFFF]; retry every 250 ms (without re-upload) until reply.
   d. Reply arrives as programEvent (0x28) == (0x424C4544, 2, nonce) AND heap clean -> ready; now write the 48-byte frame at offset len(program).
   e. If an unexpected ACK counter (heap state lost) occurs: nonce = nonce%0x7FFFFFFF+1, restart upload and challenge; old replies ignored.
   f. After ready, every frame is just a heap diff (sharedDataChange) of the changed bytes; ACKs/retransmit as above.

## 5. LUMI LED renderer

* Pre-assembled blob: `lumi_led_program.bin` (144 bytes, hex dump in `lumi_led_program.txt`; header checksum 0x071A). Pixel heap begins at heap offset 144 (= program length), 48 bytes (24 keys x 2). Declared `heapSize` in header = 48, globals = 0, functions = 3 at 0x16/0x28/0x68: initialise id 0x8C64 (i16 -0x739C), repaint 0x6F8D, handleMessage id 0xEA0B (i16 -0x15F5).
* Header (LE): u16 checksum, u16 size, u16 nFunctions, u16 nGlobals, u16 heapSize; function table {i16 id, u16 addr}; code. Checksum: `n = size; for byte in prog[2:]: n = (n*3 + byte) & 0xFFFF`.
* Equivalent LittleFoot:
  ```
  #heapsize: 48
  void initialise() { setLocalConfig(36 /*brightness*/, 100); setStatusOverlayActive(false); setUseDefaultKeyHandler(true /*touch/MIDI*/, false /*lighting*/); }
  void repaint() { for (int k = 0; k < 24; ++k) { int b = k*16;
      fillPixel(makeARGB(255, getHeapBits(b,5)<<3, getHeapBits(b+5,6)<<2, getHeapBits(b+11,5)<<3), k, 0); } }
  void handleMessage(int a, int b, int c) { if (a == 0x424C4544 && b == 2) { setLocalConfig(36,100); sendMessageToHost(0x424C4544, 2, c); } }
  ```
  (exact opcode listing is in blocksd keys.py; ship the .bin.) Native function ids = signature hash (see assembler.compute_function_id).
* Key index k = 0..23 (low to high key, as the firmware numbers the 24 keys); heap offset = prog_len + 2k.
* RGB565 little-endian: r5=r>>3, g6=g>>2, b5=b>>3; `u16 = r5 | g6<<5 | b5<<11`; byte0 = u16 & 0xFF, byte1 = u16>>8. Pure red = `1f 00`. (Reads back as r<<3,g<<2,b<<3.)
* Brightness: renderer forces hardware brightness (config 36) to 100 on init and on challenge; dim via RGB values.
* "Default key handler" retained: touch/MIDI note generation, octave, scale handling stay with firmware; only lighting is replaced.

## 6. Restoring factory lighting / persistence

* blocksd's own "reset program" = send endAPIMode(idx), clear host state, then beginAPIMode(idx) + config sync. Documented as "requests the program saved on the device"; explicitly "not a factory reset". Upload is RAM only (temporary) unless saveProgramAsDefault (deviceCommand 5) is sent; blocksd never sends it. Expect power cycle / endAPIMode / ping timeout (5 s) to revert to the factory program. Whether a power cycle reverts after cable unplug is marked "still need separate checks" in blocksd docs (docs/architecture/littlefoot.md).
* Per blocksd, ending API mode "returns to basic MIDI"; the endAPIMode/reset path has not been hardware-verified to bring back the stock lighting on LUMI specifically beyond that statement (the factory program stays active until the first LED frame, then is replaced).

## 7. Multiple blocks (DNA)

Topology index 0 = master (the USB block); others 1..n are DNA-attached, addressed via the same USB port with `idx` in the header (master routes). Each needs its own endAPI/beginAPI and its own pings (1666 ms) and its own heap/packet-index stream (blocksd keeps one RemoteHeap per device; ACK counters are per idx). Map blocks by serial (topology gives serial per index), not by idx: indices can change on topology changes. Two LUMIs joined by DNA is architecturally supported, but blocksd's hardware tests only cover a single USB LUMI and a DNA Lightpad M.

## 8. Octave

Not handled in blocksd's code. Config item 4 = OCTAVE (BlockConfigId.OCTAVE, SDK ids; also TRANSPOSE=5, OCTAVE_TOPOLOGY=8) is readable/settable via configMessage (set: type 0x10, cmd 0, 8-bit item, 32-bit signed value; read: `requestFactorySync` then `updateConfig` replies carry value/min/max; or single request cmd 1). Writable only if the device reported a range for that item. CLI example in docs: `config set ... 4 -- -1`. blocksd docs do not state whether LUMI's emitted MIDI notes already include the octave shift (UNVERIFIED; test on hardware: set item 4, press key, read note).

## 9. Reproduction snippet (blocksd venv, Python 3.13 via uv)

    uv venv --python 3.13 venv && uv pip install --python venv/bin/python -e repo --no-deps
    venv/bin/python -I -c "from blocksd.littlefoot.keys import key_led_program; open('lumi_led_program.bin','wb').write(key_led_program())"
    # full generator: gen.py (also writes golden.txt)

## 10. Unverified / unsupported per blocksd

* Verified on hardware (docs): LUMI USB firmware 1.3.9, visible RGB; Lightpad M 1.1.0 over DNA. Requires LUMI fw >= 1.3.0 (setUseDefaultKeyHandler split). Older fw: blocksd refuses key frames.
* Unverified: live MIDI/MPE preservation while lit, sustained frame rate/latency, colour calibration, cable/power-cycle recovery, macOS sleep/wake, Windows output, Bluetooth (not supported; USB MIDI only). Execution is only proven by the nonce challenge, not by visible output.
