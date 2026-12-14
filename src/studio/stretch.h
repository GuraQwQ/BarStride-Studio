#pragma once

#include <cstddef>
#include <cstdint>

struct StretchPoint
{
    std::uint64_t sourceEnd, outputEnd;
};

using StretchCancelled = bool (*)(const void*);

bool stretchWav(const wchar_t* source, std::uint64_t offset, std::uint64_t frames,
                std::uint64_t cycle, std::uint64_t phase, const StretchPoint* points,
                std::size_t count, double semitones, const wchar_t* output,
                StretchCancelled cancelled, const void* token);
