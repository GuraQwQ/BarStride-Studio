#pragma once

#include <cstddef>
#include <cstdint>

struct StretchPoint
{
    std::uint64_t sourceEnd, outputEnd;
};

struct PitchPoint
{
    std::uint64_t frame;
    std::int32_t cents;
};

struct VoiceMap
{
    double semitones, formant;
    const PitchPoint* pitch;
    std::size_t count;
    std::uint32_t preserve, reverse;
};

using StretchCancelled = bool (*)(const void*);

bool stretchWav(const wchar_t* source, std::uint64_t offset, std::uint64_t frames,
                std::uint64_t cycle, std::uint64_t phase, const StretchPoint* points,
                std::size_t count, const VoiceMap* voice, const wchar_t* output,
                StretchCancelled cancelled, const void* token);
