#include "stretch.h"

#include <algorithm>
#include <cmath>
#include <limits>
#include <memory>

#include <juce_audio_formats/juce_audio_formats.h>
#include <stretch/signalsmith-stretch.h>

bool stretchWav(const wchar_t* source, std::uint64_t offset, std::uint64_t frames,
                std::uint64_t cycle, std::uint64_t phase, const StretchPoint* points,
                std::size_t count, const VoiceMap* voice, const wchar_t* output,
                StretchCancelled cancelled, const void* token)
{
    if (!voice || !std::isfinite(voice->semitones) || std::abs(voice->semitones) > 24
        || !std::isfinite(voice->formant) || std::abs(voice->formant) > 24
        || voice->count > 4096 || (voice->count && !voice->pitch)
        || count == 0 || points == nullptr
        || points[count - 1].sourceEnd != frames)
        return false;

    for (std::size_t i = 0; i < voice->count; ++i)
        if ((i && voice->pitch[i - 1].frame >= voice->pitch[i].frame)
            || std::abs(std::llround(voice->semitones * 100) + voice->pitch[i].cents) > 2400)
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

    const auto spanFrames = cycle ? cycle : frames;
    const auto pitchAt = [&](std::uint64_t position) {
        if (!voice->count) return voice->semitones;
        // 冲刷合成延迟时保持最后一个已播放帧，不能越过剪裁点进入下一段循环。
        position = std::min(position, frames - 1);
        const auto local = cycle ? (position + phase) % cycle : position;
        const auto frame = offset + (voice->reverse ? spanFrames - 1 - local : local);
        const auto begin = voice->pitch, end = begin + voice->count;
        const auto next = std::lower_bound(begin, end, frame,
            [](const PitchPoint& point, std::uint64_t at) { return point.frame < at; });
        if (next == begin) return voice->semitones + begin->cents / 100.;
        if (next == end) return voice->semitones + (end - 1)->cents / 100.;
        const auto& left = *(next - 1);
        const auto ratio = double(frame - left.frame) / double(next->frame - left.frame);
        return voice->semitones + (left.cents + ratio * (next->cents - left.cents)) / 100.;
    };
    const auto varyingPitch = [&] {
        // 裁剪后源曲线仍保留区间外的点，只有实际播放的端点和拐点影响分析窗。
        const auto first = pitchAt(0);
        if (pitchAt(frames - 1) != first) return true;
        if (cycle && frames > cycle - phase
            && (pitchAt(cycle - phase - 1) != first || pitchAt(cycle - phase) != first))
            return true;
        return std::any_of(voice->pitch, voice->pitch + voice->count, [&](const PitchPoint& p) {
            if (p.frame < offset || p.frame - offset >= spanFrames) return false;
            const auto local = voice->reverse ? spanFrames - 1 - (p.frame - offset) : p.frame - offset;
            const auto at = local >= phase ? local - phase : spanFrames - phase + local;
            return at < frames && voice->semitones + p.cents / 100. != first;
        });
    };
    signalsmith::stretch::SignalsmithStretch<float> stretch(0);
    if (voice->count || voice->semitones != 0)
    {
        // 动态人声曲线用短窗和 10 ms 步进，避免相邻字的辅音和滑音互相涂抹。
        const bool vocal = voice->preserve && voice->count > 1 && varyingPitch();
        const auto duration = std::min(frames, points[count - 1].outputEnd) / reader->sampleRate;
        const auto window = vocal ? 0.10 : std::clamp(duration * 0.75, 0.12, 0.32);
        const auto hop = vocal ? 0.01 : std::min(0.065, window * 0.25);
        stretch.configure(channels, static_cast<int>(reader->sampleRate * window),
            static_cast<int>(reader->sampleRate * hop));
    }
    else
        stretch.presetDefault(channels, static_cast<float>(reader->sampleRate));
    stretch.setTransposeSemitones(static_cast<float>(pitchAt(0)));
    stretch.setFormantSemitones(static_cast<float>(voice->formant), voice->preserve != 0);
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

        for (int written = 0; written < available;)
        {
            const auto from = (at + written + phase) % spanFrames;
            const auto span = static_cast<int>(std::min<std::uint64_t>(spanFrames - from, available - written));
            const auto sourceFrame = voice->reverse ? spanFrames - from - span : from;
            if (!reader->read(&samples, written, span, static_cast<juce::int64>(offset + sourceFrame), true, true))
                return false;
            if (voice->reverse) samples.reverse(written, span);
            written += span;
        }
        return true;
    };
    if (voice->semitones == 0 && voice->formant == 0 && !voice->count && std::all_of(points, points + count, [](const StretchPoint& point) {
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
        // 输入预卷已由 seek 吞入，曲线时间以正在合成的源位置为准。
        if (voice->count)
            stretch.setTransposeSemitones(static_cast<float>(pitchAt((at >= static_cast<std::uint64_t>(inputLatency) ? at - inputLatency : 0) + inputCount / 2)));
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
    const int step = voice->count ? static_cast<int>(reader->sampleRate / 200) : block;
    for (std::size_t i = 0; i < count; ++i)
    {
        const auto point = points[i];
        const auto inputSize = point.sourceEnd - previous.sourceEnd;
        const auto outputSize = point.outputEnd - previous.outputEnd;
        std::uint64_t inputAt = 0;
        for (std::uint64_t outputAt = 0; outputAt < outputSize;)
        {
            const auto next = std::min(outputSize, outputAt + step);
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
        const auto advance = std::min(step, remaining);
        if (!process(frames + inputLatency, static_cast<int>(std::round(tailRate * advance)), advance))
            return false;
        remaining -= advance;
    }
    return writer->flush();
}
