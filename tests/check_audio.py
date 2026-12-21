#!/usr/bin/env python3
"""Convert fm1-live raw stereo s16le capture to WAV and verify studio audio quality."""
import math
import struct
import sys
import wave

def main():
    raw_path = sys.argv[1] if len(sys.argv) > 1 else "build/monkey_business.raw"
    wav_path = sys.argv[2] if len(sys.argv) > 2 else "build/monkey_business.wav"
    sr = 44100

    with open(raw_path, "rb") as f:
        data = f.read()
    # Align to stereo s16le frame (4 bytes)
    n_frames = len(data) // 4
    data = data[: n_frames * 4]
    if n_frames == 0:
        print("FAIL: empty audio capture")
        sys.exit(1)

    with wave.open(wav_path, "wb") as wf:
        wf.setnchannels(2)
        wf.setsampwidth(2)
        wf.setframerate(sr)
        wf.writeframes(data)

    samples = struct.unpack(f"<{n_frames * 2}h", data)
    ls = samples[0::2]
    rs = samples[1::2]

    def dbfs(x):
        return 20.0 * math.log10(max(x, 1e-9))

    sum_l = sum(ls) / n_frames / 32768.0
    sum_r = sum(rs) / n_frames / 32768.0
    dc = max(abs(sum_l), abs(sum_r))

    rms_l = math.sqrt(sum((x / 32768.0) ** 2 for x in ls) / n_frames)
    rms_r = math.sqrt(sum((x / 32768.0) ** 2 for x in rs) / n_frames)
    rms = 0.5 * (rms_l + rms_r)

    peak = max(max(abs(x) for x in ls), max(abs(x) for x in rs)) / 32768.0
    stereo_diff = math.sqrt(sum(((a - b) / 32768.0) ** 2 for a, b in zip(ls, rs)) / n_frames)

    # Simple 3-band spectral balance on first 16384 frames (DFT over representative freqs)
    dur = n_frames / sr
    print(f"WAV:        {wav_path} ({n_frames} frames, {dur:.2f} s @ {sr} Hz)")
    print(f"RMS (L/R):  {dbfs(rms_l):.2f} / {dbfs(rms_r):.2f} dBFS (avg {dbfs(rms):.2f} dBFS)")
    print(f"Peak:       {dbfs(peak):.2f} dBFS")
    print(f"DC offset:  {dc:.5f}")
    print(f"Stereo diff:{dbfs(stereo_diff):.2f} dBFS (rms={stereo_diff:.5f})")

    ok = True
    if not (-28.0 <= dbfs(rms) <= -5.0):
        print("WARN/FAIL: RMS outside expected range (-28..-5 dBFS)")
        ok = False
    if peak >= 0.999:
        print("WARN/FAIL: hard clipping detected (peak >= 0 dBFS)")
        ok = False
    if dc >= 0.02:
        print(f"WARN/FAIL: DC offset too high ({dc:.5f})")
        ok = False
    if stereo_diff < 0.002:
        print(f"WARN/FAIL: mix appears mono (diff={stereo_diff:.5f})")
        ok = False

    print("AUDIO QA:", "PASS" if ok else "CHECK")
    sys.exit(0 if ok else 1)

if __name__ == "__main__":
    main()
