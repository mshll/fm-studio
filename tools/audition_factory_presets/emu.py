"""Run the static initialiser that contains `xref` and print every write it makes to .data as JSON.

Calls are skipped; a call whose second argument points at a "$$$/" string is logged as a preset name.
usage: python emu.py <dll> <code address inside the initialiser>
"""
import json
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from capstone import CS_ARCH_X86, CS_MODE_64, Cs
from pe import PE
from unicorn import UC_ARCH_X86, UC_HOOK_CODE, UC_HOOK_MEM_WRITE, UC_MODE_64, Uc
from unicorn.x86_const import UC_X86_REG_RAX, UC_X86_REG_RCX, UC_X86_REG_RDX, UC_X86_REG_RIP, UC_X86_REG_RSP

pe = PE(sys.argv[1])
xref = int(sys.argv[2], 16)
pdata = next(s for s in pe.secs if s[0] == '.pdata')
function = None
for o in range(pdata[3], pdata[3] + pdata[4], 12):
    begin, end, _ = struct.unpack_from('<III', pe.d, o)
    if begin and pe.base + begin <= xref < pe.base + end:
        function = (pe.base + begin, pe.base + end)
if function is None:
    sys.exit('no function contains ' + sys.argv[2])

emu = Uc(UC_ARCH_X86, UC_MODE_64)
image = max(va + max(vs, rs) for _, va, vs, _, rs in pe.secs)
emu.mem_map(pe.base, (image + 0xfff) & ~0xfff)
for _, va, vs, ra, rs in pe.secs:
    emu.mem_write(pe.base + va, pe.d[ra:ra + min(rs, vs or rs)])
stack = 0x10000000
emu.mem_map(stack, 0x100000)
emu.reg_write(UC_X86_REG_RSP, stack + 0x80000)
disassembler = Cs(CS_ARCH_X86, CS_MODE_64)
data = [(pe.base + va, pe.base + va + max(vs, rs)) for name, va, vs, _, rs in pe.secs if name == '.data']
events = []


def on_code(uc, address, size, _):
    if not function[0] <= address < function[1]:
        uc.emu_stop()
        return
    instruction = next(disassembler.disasm(bytes(uc.mem_read(address, size)), address))
    if instruction.mnemonic == 'call':
        rdx, rcx = uc.reg_read(UC_X86_REG_RDX), uc.reg_read(UC_X86_REG_RCX)
        text = pe.cstr(rdx) if pe.va2off(rdx) is not None else None
        if text and text.startswith('$$$'):
            events.append(('name', rcx, text.split('=', 1)[-1]))
        uc.reg_write(UC_X86_REG_RAX, rcx)
        uc.reg_write(UC_X86_REG_RIP, address + size)
    elif instruction.mnemonic == 'ret':
        uc.emu_stop()


def on_write(uc, access, address, size, value, _):
    if any(low <= address < high for low, high in data):
        events.append(('w', address, size, value & ((1 << (8 * size)) - 1)))


emu.hook_add(UC_HOOK_CODE, on_code)
emu.hook_add(UC_HOOK_MEM_WRITE, on_write)
emu.emu_start(function[0], function[1])
print(json.dumps({'events': events}))
