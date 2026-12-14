#include "stretch.h"

#include <algorithm>
#include <cmath>
#include <limits>
#include <memory>

#include <juce_audio_formats/juce_audio_formats.h>
#include <stretch/signalsmith-stretch.h>

bool stretchWav(const wchar_t* source, std::uint64_t offset, std::uint64_t frames,
                std::uint64_t cycle, std::uint64_t phase, const StretchPoint* points,
                std::size_t count, double semitones, const wchar_t* output,
                StretchCancelled cancelled, const void* token)
{
    if (count == 0 || points == nullptr || !std::isfinite(semitones) || std::abs(semitones) > 24
        || points[count - 1].sourceEnd != frames)
        return false;

    juce::WavAudioFormat format;
    auto input = juce::File(juce::String(source)).createInputStream();
    if (!input)
        return false;
    auto reader = std::unique_ptr<juce::AudioFormatReader>(format.createReaderFor(input.release(), true));
    if (!reader || reader->sampleRate < 8000 || reader->sampleRate > 384000 || reader->lengthInSamples <= 0
        || reader->numChannels < 1 || reader->numChannels > 2
        || offset > static_cast<std::uint64_t>(reader->lengthInSamples)
        || (cycle == 0 ? frames : cycle) > static_cast<std::uint64_t>(reader->lengthInSamples) - offset
        || phase >= (cycle == 0 ? 1u : cycle))
        return false;

    const auto channels = static_cast<int>(reader->numChannels);
    const auto maxWavFrames = (std::numeric_limits<std::uint32_t>::max() - 256) / (channels * 3);
    StretchPoint previous{};
    for (std::size_t i = 0; i < count; ++i)
    {
        const auto point = points[i];
        if (point.sourceEnd <= previous.sourceEnd || point.outputEnd <= previous.outputEnd
            || point.outputEnd > maxWavFrames || point.sourceEnd > frames)
            return false;
        const auto inputSize = static_cast<double>(point.sourceEnd - previous.sourceEnd);
        const auto outputSize = static_cast<double>(point.outputEnd - previous.outputEnd);
        if (outputSize > inputSize * 4 + 1 || inputSize > outputSize * 4 + 1)
            return false;
        previous = point;
    }

    const juce::File destination(juce::String{output});
    auto stream = destination.createOutputStream();
    if (!stream || !stream->setPosition(0) || stream->truncate().failed())
        return false;
    auto writer = std::unique_ptr<juce::AudioFormatWriter>(format.createWriterFor(
        stream.get(), reader->sampleRate, reader->numChannels, 24, {}, 0));
    if (!writer)
        return false;
    stream.release();

    signalsmith::stretch::SignalsmithStretch<float> stretch(0);
    stretch.presetDefault(channels, static_cast<float>(reader->sampleRate));
    stretch.setTransposeSemitones(static_cast<float>(semitones));
    const auto inputLatency = stretch.inputLatency();
    const auto outputLatency = stretch.outputLatency();
    auto discard = outputLatency;
    constexpr int block = 8192;
    juce::AudioBuffer<float> samples(channels, std::max(block * 4 + 4, inputLatency));
    juce::AudioBuffer<float> processed(channels, block);
    const auto load = [&](std::uint64_t at, int size)
    {
        if (cancelled(token)) return false;
        const auto available = at < frames ? static_cast<int>(std::min<std::uint64_t>(frames - at, size)) : 0;
        samples.clear(available, size - available);
        if (cycle == 0)
            return available == 0 || reader->read(&samples, 0, available, static_cast<juce::int64>(offset + at), true, true);
        for (int written = 0; written < available;)
        {
            const auto from = ((at + written) % cycle + phase) % cycle;
            const auto span = static_cast<int>(std::min<std::uint64_t>(cycle - from, available - written));
            if (!reader->read(&samples, written, span, static_cast<juce::int64>(offset + from), true, true))
                return false;
            written += span;
        }
        return true;
    };
    if (cycle != 0 && semitones == 0 && std::all_of(points, points + count, [](const StretchPoint& point) {
        return point.sourceEnd == point.outputEnd;
    }))
    {
        for (std::uint64_t at = 0; at < frames;)
        {
            const auto size = static_cast<int>(std::min<std::uint64_t>(block, frames - at));
            if (!load(at, size) || !writer->writeFromAudioSampleBuffer(samples, 0, size))
                return false;
            at += size;
        }
        return writer->flush();
    }
    const auto process = [&](std::uint64_t at, int inputCount, int outputCount)
    {
        if (!load(at, inputCount))
            return false;
        stretch.process(samples.getArrayOfReadPointers(), inputCount, processed.getArrayOfWritePointers(), outputCount);
        const auto skip = std::min(outputCount, discard);
        discard -= skip;
        return skip == outputCount || writer->writeFromAudioSampleBuffer(processed, skip, outputCount - skip);
    };

    if (!load(0, inputLatency))
        return false;
    const auto firstRate = static_cast<double>(points[0].sourceEnd) / points[0].outputEnd;
    stretch.seek(samples.getArrayOfReadPointers(), inputLatency, firstRate);
    // 输入和输出分别补偿分析／合成延迟，速度变点连续经过同一个 DSP 状态。
    previous = {};
    for (std::size_t i = 0; i < count; ++i)
    {
        const auto point = points[i];
        const auto inputSize = point.sourceEnd - previous.sourceEnd;
        const auto outputSize = point.outputEnd - previous.outputEnd;
        std::uint64_t inputAt = 0;
        for (std::uint64_t outputAt = 0; outputAt < outputSize;)
        {
            const auto next = std::min(outputSize, outputAt + block);
            const auto inputNext = (next * inputSize + outputSize / 2) / outputSize;
            if (!process(previous.sourceEnd + inputAt + inputLatency, static_cast<int>(inputNext - inputAt),
                         static_cast<int>(next - outputAt)))
                return false;
            inputAt = inputNext;
            outputAt = next;
        }
        previous = point;
    }
    const StretchPoint beforeEnd = count > 1 ? points[count - 2] : StretchPoint{};
    const auto tailRate = double(previous.sourceEnd - beforeEnd.sourceEnd) / double(previous.outputEnd - beforeEnd.outputEnd);
    for (int remaining = outputLatency; remaining > 0;)
    {
        const auto advance = std::min(block, remaining);
        if (!process(frames, static_cast<int>(std::round(tailRate * advance)), advance))
            return false;
        remaining -= advance;
    }
    return writer->flush();
}
