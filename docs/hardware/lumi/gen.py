from blocksd.littlefoot.keys import key_led_program, KEY_HEAP_SIZE
from blocksd.littlefoot.lifecycle import RENDERER_READY_MARKER, KEY_RENDERER
from blocksd.protocol.builder import *
from blocksd.protocol.data_change import build_data_change_packet
from blocksd.protocol.remote_heap import RemoteHeap
from blocksd.protocol.constants import SERIAL_DUMP_REQUEST
from blocksd.led.bitmap import Color
import sys
out = sys.argv[1]
p = key_led_program()
open(out+"/lumi_led_program.bin","wb").write(p)
with open(out+"/lumi_led_program.txt","w") as f:
    f.write(f"len={len(p)}\n")
    for i in range(0,len(p),16):
        f.write(f"{i:04x}  {p[i:i+16].hex(' ')}\n")
h=lambda b:b.hex(' ')
g=[]
g.append(f"program_len {len(p)}  pixel_heap_offset {len(p)}  heap_total {len(p)+KEY_HEAP_SIZE}")
g.append("serial_request  "+h(SERIAL_DUMP_REQUEST))
for idx in (0,1):
    g.append(f"begin_api idx={idx}  "+h(build_begin_api_mode(idx)))
    g.append(f"end_api idx={idx}  "+h(build_end_api_mode(idx)))
    g.append(f"ping idx={idx}  "+h(build_ping(idx)))
    g.append(f"request_topology idx={idx}  "+h(build_request_topology(idx)))
g.append("config_set idx=0 item=4(octave) value=-1  "+h(build_config_set(0,4,-1)))
g.append("config_set idx=0 item=4 value=2  "+h(build_config_set(0,4,2)))
g.append("config_request_factory_sync idx=0  "+h(build_config_request_factory_sync(0)))
g.append("config_request item=4 idx=0  "+h(build_config_request(0,4)))
g.append("challenge program_event idx=0 nonce=12345  "+h(build_program_event(0,(RENDERER_READY_MARKER,KEY_RENDERER,12345))))
# real upload via RemoteHeap, fresh state, first packet
hp=RemoteHeap(7200)
hp.set_bytes(0,bytes(7200)); hp.set_bytes(0,p)
pk=[]
while True:
    x=hp.send_changes(0,now=0.0)
    if x is None: break
    pk.append(x)
    hp.handle_ack((hp.packet_index-1)&0x3ff) if False else None
    if len(pk)>40: break
g.append(f"upload (fresh RemoteHeap 7200, no acks) packets_before_inflight_limit={len(pk)}")
for i,x in enumerate(pk[:3]): g.append(f" upload_packet[{i}] len={len(x)}  "+h(x))
# ack all, flush rest
hp2=RemoteHeap(7200); hp2.set_bytes(0,p)
n=0; idxs=[]
while True:
    x=hp2.send_changes(0,now=0.0)
    if x is None:
        if hp2.in_flight_count==0: break
        hp2.handle_ack(hp2._messages[-1].packet_index); continue
    n+=1
    hp2.handle_ack(hp2._messages[-1].packet_index)
g.append(f"total_upload_packets_code_only_with_acks={n}")
# heap write key0 red: pixel heap after code
red=Color(255,0,0).to_rgb565()
g.append(f"red rgb565 bytes {red[0]:02x} {red[1]:02x}")
cur=bytearray(7200); cur[:len(p)]=p
tgt=bytearray(cur); tgt[len(p):len(p)+2]=bytes(red)
g.append("heap_write key0 red (diff from code-only confirmed state, pkt idx 5)  "+h(build_data_change_packet(0,5,cur,tgt)))
g.append("heap_write key0 red pkt idx 0  "+h(build_data_change_packet(0,0,cur,tgt)))
# full 48-byte frame all red
tgt2=bytearray(cur)
for k in range(24): tgt2[len(p)+2*k:len(p)+2*k+2]=bytes(red)
g.append("heap_write all24 red pkt idx 6  "+h(build_data_change_packet(0,6,cur,tgt2)))
# decode examples: ack
from blocksd.protocol.packing import Packed7BitWriter
from blocksd.protocol.checksum import calculate_checksum
def dev_msg(idx,body):
    w=Packed7BitWriter(256); w.write_bits(0x12345678,32)
    body(w); pl=w.get_data()
    return bytes([0xF0,0,0x21,0x10,0x77,0x40|idx])+pl+bytes([calculate_checksum(pl),0xF7])
def ack(w): w.write_bits(2,7); w.write_bits(5,10)
g.append("sample device->host packetACK counter=5 ts=0x12345678 idx=0  "+h(dev_msg(0,ack)))
open(out+"/golden.txt","w").write("\n".join(g)+"\n")
print("\n".join(g)[:3000])
