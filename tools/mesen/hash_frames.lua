-- sfcrecomp — script de hachage de frames pour Mesen2 (mode --testrunner).
--
-- Protocole (voir docs/TESTING.md) :
--   HASH <frame> <16 chiffres hex>   hash FNV-1a 64 de chaque frame affichée
--   DONE frames=<n> cycles=<c> master=<m>
--
-- Le hash couvre : "SFCF", u32le(width), u32le(height), puis pour chaque pixel
-- (ordre ligne par ligne) les octets R, G, B (pixel & 0xFFFFFF).
--
-- Le script n'a pas accès à os/io dans Mesen ; le nombre de frames est
-- injecté par tools/run-mesen-harness.sh (remplacement de la ligne ci-dessous).

local MAX_FRAMES = 60

local FNV_OFFSET = 0xcbf29ce484222325
local FNV_PRIME = 0x100000001b3

local function fnv_byte(h, b)
  h = h ~ b
  h = h * FNV_PRIME
  return h
end

local function fnv_string(h, s)
  for i = 1, #s do
    h = fnv_byte(h, s:byte(i))
  end
  return h
end

local function fnv_u32le(h, v)
  h = fnv_byte(h, v & 0xFF)
  h = fnv_byte(h, (v >> 8) & 0xFF)
  h = fnv_byte(h, (v >> 16) & 0xFF)
  h = fnv_byte(h, (v >> 24) & 0xFF)
  return h
end

local frames = 0

local function on_end_frame()
  frames = frames + 1
  if frames > MAX_FRAMES then
    return
  end

  local size = emu.getScreenSize()
  local w, h = size.width, size.height
  local buf = emu.getScreenBuffer()

  local hash = FNV_OFFSET
  hash = fnv_string(hash, "SFCF")
  hash = fnv_u32le(hash, w)
  hash = fnv_u32le(hash, h)

  local count = w * h
  for i = 1, count do
    local px = buf[i]
    hash = fnv_byte(hash, (px >> 16) & 0xFF)
    hash = fnv_byte(hash, (px >> 8) & 0xFF)
    hash = fnv_byte(hash, px & 0xFF)
  end

  print(string.format("HASH %d %016x", frames, hash))

  if frames == MAX_FRAMES then
    print(string.format(
      "DONE frames=%d cycles=%d master=%d",
      frames, emu.getCpuCycleCount(), emu.getMasterClock()
    ))
    emu.stop()
  end
end

emu.addEventCallback(on_end_frame, emu.eventType.endFrame)
