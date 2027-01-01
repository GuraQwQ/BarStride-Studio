#include "stretch.h"
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <avrt.h>
#pragma comment(lib, "Avrt.lib")
#include <shobjidl.h>
#include <wrl.h>
#include <tracktion_engine/tracktion_engine.h>
#include <sfizz.h>
#pragma push_macro("DBG")
#undef DBG
#include <parser/Parser.h>
#include <parser/ParserListener.h>
#pragma pop_macro("DBG")
#include <tracktion_engine/plugins/external/tracktion_ExternalAutomatableParameter.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <chrono>
#include <cstdint>
#include <iterator>
#include <future>
#include <limits>
#include <map>
#include <set>
#include <span>
#include <string_view>
#include <tuple>
#include <type_traits>
#include <unordered_map>
#include <unordered_set>

namespace tracktion { inline namespace engine
{
using BarStrideMidiSequence = std::shared_ptr<std::vector<juce::MidiMessageSequence>>;
using BarStrideMidiTable = std::unordered_map<const MidiClip*, BarStrideMidiSequence*>;
static thread_local BarStrideMidiTable* currentMidiTable = nullptr;

BarStrideMidiSequence* barstrideMidiCache (MidiClip& clip)
{
    if (currentMidiTable)
        if (auto it = currentMidiTable->find(&clip); it != currentMidiTable->end())
            return it->second;
    return nullptr;
}
}}

namespace juce { bool vst3ParameterWritable(const AudioProcessorParameter&); }

namespace
{
namespace te = tracktion::engine;

constexpr double ticksPerBeat = 960.0;
constexpr float parameterScale = 1000000.0f;
constexpr int testBlock = 256;
constexpr int testOutputs = 6;
constexpr int maxChannelCount = 64;
constexpr auto computerMidiId = "computer-keyboard";
constexpr auto computerMidiName = "BarStride Computer Keyboard";

juce::String computerMidiDeviceId()
{
    return "vmidiin_" + juce::String::toHexString(juce::String(computerMidiName).hashCode());
}

std::unique_ptr<juce::AudioFormatReader> openWav(std::unique_ptr<juce::FileInputStream> stream)
{
    if (!stream || !stream->openedOk())
        return {};
    juce::WavAudioFormat format;
    return std::unique_ptr<juce::AudioFormatReader>(format.createReaderFor(stream.release(), true));
}

std::unique_ptr<juce::AudioFormatReader> openImportWav(const juce::File& file)
{
    auto stream = file.createInputStream();
    if (!stream || stream->getTotalLength() < 12 || stream->readInt() != 0x46464952)
        return {};
    const auto end = 8 + juce::int64(static_cast<std::uint32_t>(stream->readInt()));
    if (end < 12 || end > stream->getTotalLength() || stream->readInt() != 0x45564157)
        return {};

    // JUCE 可将截断的采样补零。导入先检查声明的块边界和完整帧。
    std::uint32_t frameBytes = 0;
    bool hasSamples = false;
    while (stream->getPosition() + 8 <= end)
    {
        const auto chunk = stream->readInt();
        const auto size = static_cast<std::uint32_t>(stream->readInt());
        const auto next = stream->getPosition() + size;
        if (next > end)
            return {};
        if (chunk == 0x20746d66)
        {
            if (size < 16 || frameBytes != 0)
                return {};
            stream->skipNextBytes(12);
            frameBytes = static_cast<std::uint16_t>(stream->readShort());
        }
        else if (chunk == 0x61746164)
        {
            if (hasSamples || frameBytes == 0 || size == 0 || size % frameBytes != 0)
                return {};
            hasSamples = true;
        }
        if (!stream->setPosition(std::min(end, next + (size & 1u))))
            return {};
    }
    if (!hasSamples || !stream->setPosition(0))
        return {};
    return openWav(std::move(stream));
}

struct Note
{
    std::uint32_t id, pitch, start, length, velocity;
    bool operator==(const Note&) const = default;
};

struct MidiControlView
{
    std::uint32_t tick, controller, value;
    bool operator==(const MidiControlView&) const = default;
};

struct ClipView
{
    std::uint32_t id, start, length;
    const Note* notes;
    size_t noteCount;
    const MidiControlView* controls;
    size_t controlCount;
};

struct AutomationPointView
{
    std::uint32_t tick, value, curve;
    std::int32_t bend;
    bool operator==(const AutomationPointView&) const = default;
};

enum class AutomationKind : std::uint32_t { plugin, volume, pan, send, mute, bypass, macro };

struct AutomationView
{
    AutomationKind kind;
    std::uint32_t slot, parameter;
    const AutomationPointView* points;
    size_t count;
};

// 宏使用专用参数槽，与乐器和用户效果链分开。
constexpr auto macroSlot = std::numeric_limits<std::uint32_t>::max();

struct ParameterView
{
    std::uint32_t slot, index, value;
};

enum class BuiltinInstrument : std::uint32_t { synth, drumKit, brightLead, electricKeys, subBass, warmPad, softPluck, organ,
    piano, electricBass, acousticDrums, classicalGuitar, soloViolin, customDrums,
    stackedSaw, pulseArp, reeseBass, deepSub, garagePluck, glassBell,
    grainVeil, airPad, filterRise, chordStab, liquidKeys, downSweep,
    grand, fmKeys, ensemble, spiccato, celli, harp, flute, horn, marimba, circuitKit, driveKit, pulseKit,
    cleanGuitar, driveGuitar, latelyBass, wurlitzer, foundKit, shakerKit };
enum class BuiltinEffect : std::uint32_t { none, lowPass, compressor, equaliser, reverb, highPass, delay, chorus, limiter, saturation, dynamicEq,
    multibandCompressor, deEsser, transientShaper, convolution, stereoImager, phaseAlign, mastering };

struct EffectView
{
    std::uint32_t id;
    BuiltinEffect builtin;
    const wchar_t* path;
    const wchar_t* state;
    const wchar_t* classUid;
    std::uint32_t source, port;
};

enum class SendTap : std::uint32_t { preFx, preFader, postFader };

struct SendView
{
    std::uint32_t bus;
    std::int32_t db;
    SendTap tap;
    std::uint32_t enabled;
};

struct AudioClipView
{
    std::uint32_t id, end, sampleRate;
    std::int32_t gainCentidb;
    double startTick;
    std::uint64_t offset, frames;
    std::uint64_t fadeInNs, fadeOutNs;
    const wchar_t* path;
    std::uint32_t frozen;
};

struct TrackView
{
    std::uint32_t id, midiChannel;
    std::int32_t gain, pan;
    std::uint32_t outputEnabled, triggerEnabled;
    BuiltinInstrument builtinInstrument;
    std::uint32_t bus, outputBus;
    const SendView* sends;
    size_t sendCount;
    const ClipView* clips;
    size_t clipCount;
    const wchar_t* instrument;
    const wchar_t* instrumentState;
    const wchar_t* instrumentUid;
    const EffectView* effects;
    size_t effectCount;
    const ParameterView* parameters;
    size_t parameterCount;
    const AutomationView* automation;
    size_t automationCount;
    const AudioClipView* audioClips;
    size_t audioClipCount;
    std::uint32_t audio;
};

struct TimingPoint
{
    std::uint32_t tick, microsPerQuarter, numerator, denominator;
    std::uint64_t microsTicks, meterTicks;
    bool operator==(const TimingPoint&) const = default;
};

struct ProjectClock
{
    std::uint32_t microsPerQuarter, numerator, denominator;
    std::int32_t masterDb;
    const TimingPoint* points;
    std::size_t count;
    const EffectView* effects = nullptr;
    std::size_t effectCount = 0;
    const ParameterView* parameters = nullptr;
    std::size_t parameterCount = 0;

    const AutomationView* automation = nullptr;
    std::size_t automationCount = 0;

    void bypassMaster() { masterDb = 0; effects = nullptr; effectCount = 0; parameters = nullptr; parameterCount = 0; automation = nullptr; automationCount = 0; }

    std::span<const TimingPoint> view() const { return {points, count}; }

    bool sameTiming(const ProjectClock& other) const
    {
        return microsPerQuarter == other.microsPerQuarter && numerator == other.numerator
            && denominator == other.denominator && std::ranges::equal(view(), other.view());
    }

    TimingPoint at(double position, auto field) const
    {
        const auto span = view();
        const auto it = std::ranges::upper_bound(span, position, {}, field);
        return it == span.begin() ? TimingPoint{0, microsPerQuarter, numerator, denominator, 0, 0} : *std::prev(it);
    }

    tracktion::BeatPosition meterBeatAt(double tick) const
    {
        const auto point = at(tick, &TimingPoint::tick);
        return tracktion::BeatPosition::fromBeats((static_cast<double>(point.meterTicks)
            + (tick - point.tick) * point.denominator) / (4.0 * ticksPerBeat));
    }

    tracktion::TimePosition timeAt(double tick) const
    {
        const auto point = at(tick, &TimingPoint::tick);
        return tracktion::TimePosition::fromSeconds((static_cast<double>(point.microsTicks)
            + (tick - point.tick) * point.microsPerQuarter) / (1000000.0 * ticksPerBeat));
    }

    double tickAt(double seconds) const
    {
        const auto microsTicks = seconds * (1000000.0 * ticksPerBeat);
        const auto point = at(microsTicks, &TimingPoint::microsTicks);
        return point.tick + (microsTicks - static_cast<double>(point.microsTicks)) / point.microsPerQuarter;
    }
};

struct TransportState
{
    double tick;
    std::uint32_t playing, deviceReady, recording, countingIn;
};

struct StereoLevel { float left = 0.0f, right = 0.0f; };
struct MasterMeter { float lufs = -std::numeric_limits<float>::infinity(), left = 0.0f, right = 0.0f; };

class EngineProperties final : public juce::PropertiesFile
{
public:
    explicit EngineProperties(const juce::File& path) : PropertiesFile(path, deferredOptions())
    {
        if (!isValidFile())
            juce::Logger::writeToLog(juce::String::fromUTF8("无法读取 Settings.xml，本次保留原文件"));
    }

    ~EngineProperties() override
    {
        timer.stopTimer();
        finishWrite();
        if (!needsToBeSaved()) return;
        // 基类析构会直接覆盖磁盘文件，退出时也走同一套读写检查。
        setNeedsToBeSaved(false);
        if (!writeSettings(getFile(), getAllProperties())) reportFailure();
    }

private:
    static Options deferredOptions()
    {
        Options result;
        result.millisecondsBeforeSaving = -1;
        return result;
    }

    void propertyChanged() override
    {
        if (!isValidFile()) { sendChangeMessage(); return; }
        PropertiesFile::propertyChanged();
        timer.startTimer(2000);
    }

    static void reportFailure()
    {
        juce::Logger::writeToLog(juce::String::fromUTF8("无法保存引擎设置 Settings.xml"));
    }

    static bool writeSettings(const juce::File& path, const juce::StringPairArray& values)
    {
        juce::PropertiesFile copy(path, deferredOptions());
        if (!copy.isValidFile()) return false;
        if (copy.getAllProperties() == values) return true;
        copy.getAllProperties() = values;
        return copy.save();
    }

    void finishWrite()
    {
        if (!writer.valid()) return;
        try { if (writer.get()) return; }
        catch (...) {}
        setNeedsToBeSaved(true);
        reportFailure();
    }

    void saveSnapshot()
    {
        if (writer.valid() && writer.wait_for(std::chrono::seconds(0)) != std::future_status::ready) return;
        finishWrite();
        // JUCE 保存时会持锁同步磁盘，只在复制当前键值时占用原设置锁。
        try
        {
            juce::StringPairArray values(false);
            {
                const juce::ScopedLock lock(getLock());
                if (!needsToBeSaved()) { timer.stopTimer(); return; }
                values = getAllProperties();
                setNeedsToBeSaved(false);
            }
            writer = std::async(std::launch::async, writeSettings, getFile(), values);
        }
        catch (...) { setNeedsToBeSaved(true); reportFailure(); }
    }

    std::future<bool> writer;
    juce::TimedCallback timer{[this] { saveSnapshot(); }};
};

class Settings final : public te::PropertyStorage
{
public:
    explicit Settings(juce::File path) : PropertyStorage("BarStride Studio"), folder(std::move(path)) {}
    juce::PropertiesFile& getPropertiesFile() override { return properties; }
    juce::File getAppPrefsFolder() override { return folder; }
    juce::File getAppCacheFolder() override { return folder; }
    juce::var getProperty(te::SettingID setting, const juce::var& fallback) override
    {
        // 工作台只写显式录音，逐轨保留默认的 30 秒回溯缓存会随输入数放大。
        if (setting == te::SettingID::retrospectiveRecord) return 0;
        return PropertyStorage::getProperty(setting, fallback);
    }
private:
    juce::File folder;
    EngineProperties properties{folder.getChildFile("Settings.xml")};
};

class DeviceBehaviour final : public te::EngineBehaviour
{
public:
    explicit DeviceBehaviour(std::uint32_t threads) : hostedThreads(threads) {}
    std::vector<te::WaveDeviceDescription> routedInputs;

    te::EditLimits getEditLimits() override
    {
        auto limits = te::EngineBehaviour::getEditLimits();
        // 主输出插件、轨道内置插件、总线发送和耳返也占用插槽。
        limits.maxNumMasterPlugins = 64 + 1;
        limits.maxPluginsOnTrack = limits.maxNumTracks + 128;
        return limits;
    }

    bool isDescriptionOfWaveDevicesSupported() override { return true; }
    void describeWaveDevices(std::vector<te::WaveDeviceDescription>& devices, juce::AudioIODevice& device, bool input) override
    {
        // JUCE 将已启用的物理通道压紧。每个录音目标独占一个逻辑输入，允许同源单双声道并录。
        const auto count = (input ? device.getActiveInputChannels() : device.getActiveOutputChannels()).countNumberOfSetBits();
        if (input)
        {
            if (!routedInputs.empty())
            {
                for (const auto& route : routedInputs)
                    if (route.channels.back().indexInDevice >= count) return;
                devices = routedInputs;
            }
            else if (count > 0)
                devices.emplace_back("BarStride Input", 0, count == 2 ? 1 : -1, true);
            return;
        }
        for (int i = 0; i < count; i += 2)
            devices.emplace_back("BarStride Output " + juce::String(i + 1), i, i + 1 < count ? i + 1 : -1, true);
    }

    juce::MidiMessageSequence createPlaybackMidiSequence(const te::MidiList& list, te::MidiClip& clip, te::MidiList::TimeBase tb, bool mpe) override
    {
        const auto events=clip.state.getProperty("barstrideMPE");
        if (!mpe || !events.isBinaryData())
            return te::MidiList::createDefaultPlaybackMidiSequence(list,clip,tb,mpe);

        juce::MidiMessageSequence sequence;
        juce::MemoryInputStream stream(*events.getBinaryData(),false);
        while (stream.getNumBytesRemaining()>=12)
        {
            const auto beat=stream.readDouble();
            const auto word=static_cast<unsigned>(stream.readInt());
            const auto status=word&255;
            const auto time=tb==te::MidiList::TimeBase::seconds
                ? clip.edit.tempoSequence.toTime(tracktion::BeatPosition::fromBeats(beat)).inSeconds() : beat;
            const unsigned char bytes[]{static_cast<unsigned char>(status),static_cast<unsigned char>(word>>8),static_cast<unsigned char>(word>>16)};
            sequence.addEvent(juce::MidiMessage(bytes,(status&0xe0)==0xc0?2:3,time));
        }
        sequence.updateMatchedPairs();
        return sequence;
    }

    bool autoInitialiseDeviceManager() override { return false; }
    bool shouldOpenAudioInputByDefault() override { return false; }
    int getNumberOfCPUsToUseForAudio() override
    {
        return hostedThreads ? static_cast<int>(hostedThreads) : EngineBehaviour::getNumberOfCPUsToUseForAudio();
    }
private:
    const std::uint32_t hostedThreads;
};

struct RuntimeClip
{
    te::MidiClip::Ptr clip;
    std::unordered_map<std::uint32_t, te::MidiNote*> notes;
    std::vector<Note> lastNotes;
    te::BarStrideMidiSequence playback;
    std::uint64_t noteTiming{};
    std::uint32_t noteStart{};
    std::vector<MidiControlView> controls;
    std::vector<double> controlBeats;

    void replaceControls(std::span<const MidiControlView> values, std::uint32_t clipStart, const ProjectClock& clock)
    {
        const auto origin = clock.meterBeatAt(clipStart);
        const auto beatAt = [&](const auto& control) { return clock.meterBeatAt(clipStart + control.tick) - origin; };
        if (std::ranges::equal(controls, values)
            && std::ranges::equal(controlBeats, values, std::equal_to{}, std::identity{},
                                  [&](const auto& control) { return beatAt(control).inBeats(); }))
            return;
        auto& sequence = clip->getSequence();
        sequence.removeAllControllers(nullptr);
        controls.assign(values.begin(), values.end());
        controlBeats.clear();
        const bool mpe=!controls.empty() && (controls.front().controller&0x10000u)!=0;
        clip->setMPEMode(mpe);
        if (mpe)
        {
            juce::MemoryOutputStream events;
            for (const auto& control : controls)
            {
                const auto beat=beatAt(control).inBeats();
                controlBeats.push_back(beat);
                events.writeDouble(beat);
                events.writeInt(static_cast<int>((control.controller&255)|(control.value<<8)));
            }
            clip->state.setProperty("barstrideMPE",events.getMemoryBlock(),nullptr);
            clip->changed();
            return;
        }
        clip->state.removeProperty("barstrideMPE",nullptr);
        for (const auto& control : controls)
        {
            const auto beat = beatAt(control).inBeats();
            controlBeats.push_back(beat);
            constexpr auto pitchBend = te::MidiControllerEvent::pitchWheelType;
            static_assert(pitchBend == 0x1005 && te::MidiControllerEvent::programChangeType == 0x1001);
            const auto value = control.controller == pitchBend ? control.value : control.value << 7;
            sequence.addControllerEvent(tracktion::BeatPosition::fromBeats(beat), control.controller, value, nullptr);
        }
    }

    void replaceNotes(const Note* values, size_t count, std::uint32_t clipStart, const ProjectClock& clock, std::uint64_t timing)
    {
        // 变拍和片段位置都会影响局部拍点，不能只比较乐谱内容。
        const std::span<const Note> next(values,count);
        if (noteTiming == timing && (noteStart == clipStart || clock.count == 0) && std::ranges::equal(lastNotes,next))
            return;
        noteTiming=0;
        const auto clipBeat = clock.meterBeatAt(clipStart);
        auto& sequence = clip->getSequence();
        auto previous = std::move(notes);
        notes.clear();
        for (size_t i = 0; i < count; ++i)
        {
            const auto& value = values[i];
            const auto tick = clipStart + value.start;
            const auto onset = clock.meterBeatAt(tick);
            const auto start = tracktion::BeatPosition::fromBeats((onset - clipBeat).inBeats());
            const auto length = clock.meterBeatAt(tick + value.length) - onset;
            if (auto found = previous.find(value.id); found != previous.end())
            {
                auto* note = found->second;
                if (note->getStartBeat() != start || note->getLengthBeats() != length)
                    note->setStartAndLength(start, length, nullptr);
                if (note->getNoteNumber() != static_cast<int>(value.pitch))
                    note->setNoteNumber(static_cast<int>(value.pitch), nullptr);
                if (note->getVelocity() != static_cast<int>(value.velocity))
                    note->setVelocity(static_cast<int>(value.velocity), nullptr);
                notes.emplace(value.id, note);
                previous.erase(found);
            }
            else
            {
                notes.emplace(value.id, sequence.addNote(static_cast<int>(value.pitch), start, length,
                                                          static_cast<int>(value.velocity), 0, nullptr));
            }
        }
        for (const auto& unused : previous)
            sequence.removeNote(*unused.second, nullptr);
        lastNotes.assign(next.begin(),next.end());
        noteStart=clipStart;
        noteTiming=timing;
    }
};

class PluginWindow final : public juce::DocumentWindow
{
public:
    explicit PluginWindow(juce::String name)
        : DocumentWindow(std::move(name), juce::Colours::black, juce::DocumentWindow::closeButton)
    {
        setUsingNativeTitleBar(true);
    }

    void closeButtonPressed() override
    {
        setVisible(false);
        clearContentComponent();
    }
};

std::uint32_t nativeId(const juce::AudioProcessorParameter& parameter)
{
    const auto& hosted = dynamic_cast<const juce::HostedAudioProcessorParameter&>(parameter);
    return static_cast<std::uint32_t>(hosted.getParameterID().getLargeIntValue());
}

class StudioDynamicEQ : public te::Plugin
{
public:
    inline static constexpr const char* ids[] = { "center", "Q", "threshold", "reduction", "attack", "release", "transient", "width" };
    inline static constexpr float defaults[] = { 6500, 1.2f, -24, 6, 2, 80, 0, 100 };
    inline static constexpr const char* units[] = { "Hz", "", "dBFS", "dB", "ms", "ms", "dB", "%" };

    explicit StudioDynamicEQ(te::PluginCreationInfo info) : Plugin(info)
    {
        const auto param = [&](int i, const char* name, float lo, float hi) {
            values[i] = addParam(ids[i], name, {lo, hi},
                [i](float v) { return juce::String(v, 2) + " " + units[i]; },
                [](const juce::String& s) { return s.getFloatValue(); });
            values[i]->setParameter(defaults[i], juce::dontSendNotification);
        };
        param(0, "Center", 40, 18000);
        param(1, "Q", 0.25f, 8);
        param(2, "Threshold", -60, 0);
        param(3, "Reduction", 0, 18);
        param(4, "Attack", 0.2f, 50);
        param(5, "Release", 10, 500);
        param(6, "Transient", -12, 12);
        param(7, "Width", 0, 200);
    }

    ~StudioDynamicEQ() override { notifyListenersOfDeletion(); }
    juce::String getName() const override { return "Dynamic EQ"; }
    juce::String getSelectableDescription() override { return getName(); }
    void initialise(const te::PluginInitialisationInfo& info) override
    {
        rate = static_cast<float>(info.sampleRate);
        for (auto& v : smooth) v.reset(rate, 0.005);
        wet.reset(rate, 0.005);
        reset();
    }
    void deinitialise() override {}
    void reset() override
    {
        for (size_t i = 0; i < std::size(values); ++i)
            smooth[i].setCurrentAndTargetValue(values[i]->getCurrentValue());
        filters[0] = filters[1] = {};
        envelope = fast = slow = 0;
        firstBlock = true;
    }
    void applyToBuffer(const te::PluginRenderContext& context) override
    {
        auto* buffer = context.destBuffer;
        if (!buffer || !buffer->getNumChannels()) return;
        const juce::ScopedNoDenormals guard;
        if (firstBlock) wet.setCurrentAndTargetValue(bypassed ? 0.0f : 1.0f);
        firstBlock = false;
        wet.setTargetValue(bypassed ? 0.0f : 1.0f);
        auto* const* out = buffer->getArrayOfWritePointers();
        const int channels = std::min(2, buffer->getNumChannels());
        for (size_t i = 0; i < std::size(values); ++i)
            smooth[i].setTargetValue(values[i]->getCurrentValue());
        const auto coeff = [&](float ms) { return 1 - std::exp(-1000.0f/(rate*ms)); };
        const auto quick = coeff(1.5f), sustain = coeff(40);
        for (int i = context.bufferStartSample; i < context.bufferStartSample + context.bufferNumSamples; ++i)
        {
            // 状态变量滤波器取单位峰值带通，双声道共用包络，避免齿音牵动左右声像。
            const auto g = std::tan(juce::MathConstants<float>::pi * std::min(0.45f, smooth[0].getNextValue()/rate));
            const auto k = 1.0f/smooth[1].getNextValue();
            const auto norm = 1.0f/(1.0f + g*(g+k));
            float band[2], peak = 0, level = 0;
            for (int c = 0; c < channels; ++c)
            {
                const float x = out[c][i];
                auto& f = filters[c];
                const float v1 = norm * (f.a + g*(x - f.b));
                const float v2 = f.b + g*v1;
                f.a = 2*v1 - f.a;
                f.b = 2*v2 - f.b;
                band[c] = k*v1;
                peak = std::max(peak, std::abs(band[c]));
                level = std::max(level, std::abs(x));
            }
            const auto attack = smooth[4].getNextValue(), release = smooth[5].getNextValue();
            envelope += (peak - envelope)*coeff(peak > envelope ? attack : release);
            const auto over = juce::Decibels::gainToDecibels(envelope) - smooth[2].getNextValue();
            const float cut = juce::Decibels::decibelsToGain(-std::clamp(over, 0.0f, smooth[3].getNextValue())) - 1;
            fast += (level - fast)*quick;
            slow += (level - slow)*sustain;
            const float gain = juce::Decibels::decibelsToGain(smooth[6].getNextValue()*std::max(0.0f, (fast-slow)/(fast+0.0001f)));
            const auto mix = wet.getNextValue();
            for (int c = 0; c < channels; ++c)
            {
                const auto x = out[c][i];
                out[c][i] += mix*((x+cut*band[c])*gain-x);
            }
            const float width = smooth[7].getNextValue()*0.01f;
            if (channels == 2 && width != 1)
            {
                const float diff = (out[0][i]-out[1][i])*0.5f*(width-1)*mix;
                out[0][i] += diff;
                out[1][i] -= diff;
            }
        }
    }
    bool bypassed = false;
private:
    bool firstBlock = true;
    juce::SmoothedValue<float> wet;
    te::AutomatableParameter::Ptr values[8];
    juce::SmoothedValue<float> smooth[8];
    struct State { float a = 0, b = 0; } filters[2];
    float rate = 48000, envelope = 0, fast = 0, slow = 0;
};

#include "processing.inc"

class StudioProcessor : public te::Plugin
{
public:
    StudioProcessor(te::PluginCreationInfo info, std::span<const processing::Field> params)
        : Plugin(info), fields(params)
    {
        for (const auto& field : fields)
        {
            auto param = addParam(field.id, field.name, {field.low, field.high},
                [field](float v) -> juce::String {
                    if (field.toggle) return v >= 0.5f ? "On" : "Off";
                    if (std::string_view(field.id) == "space")
                        return juce::String(v, 2) + (v == 0 ? " Room" : v == 1 ? " Plate" : v == 2 ? " Hall" : "");
                    return juce::String(v, 2) + " " + field.unit;
                },
                [](const juce::String& text) { return text == "On" ? 1.0f : text.getFloatValue(); });
            param->setParameter(field.initial, juce::dontSendNotification);
            values.push_back(param);
        }
    }
    ~StudioProcessor() override { notifyListenersOfDeletion(); }
    juce::String getSelectableDescription() override { return getName(); }
    void deinitialise() override {}
    std::span<const processing::Field> fields;
    std::vector<te::AutomatableParameter::Ptr> values;
    bool bypassed = false;
};

template<typename Processor>
class StudioEffect : public StudioProcessor
{
public:
    explicit StudioEffect(te::PluginCreationInfo info) : StudioProcessor(info, Processor::fields) {}
    juce::String getName() const override { return Processor::name; }
    double getTailLength() const override { return Processor::tail; }
    double getLatencySeconds() override { return dsp.latency / static_cast<double>(dsp.rate); }
    void initialise(const te::PluginInitialisationInfo& info) override
    {
        dsp.rate = static_cast<float>(info.sampleRate);
        capacity = std::max(1, info.blockSizeSamples);
        dsp.prepare({info.sampleRate, static_cast<juce::uint32>(capacity), 2});
        for (auto& v : smooth) v.reset(info.sampleRate, 0.005);
        wet.reset(info.sampleRate, 0.005);
        reset();
    }
    void reset() override
    {
        dsp.reset();
        firstBlock = true;
    }
    void applyToBuffer(const te::PluginRenderContext& context) override
    {
        auto* buffer = context.destBuffer;
        if (!buffer || !buffer->getNumChannels() || context.bufferNumSamples <= 0) return;
        const juce::ScopedNoDenormals guard;
        const auto target = [&](auto& ramp, float value) {
            if (firstBlock) ramp.setCurrentAndTargetValue(value);
            else ramp.setTargetValue(value);
        };
        target(wet, bypassed ? 0.0f : 1.0f);
        for (size_t i = 0; i < fields.size(); ++i)
        {
            const auto v = values[i]->getCurrentValue();
            target(smooth[i], fields[i].toggle ? float(v >= 0.5f) : v);
        }
        firstBlock = false;
        const bool stereo = buffer->getNumChannels() >= 2;
        for (int offset = 0; offset < context.bufferNumSamples; offset += capacity)
        {
            const int start = context.bufferStartSample + offset;
            const int count = std::min(capacity, context.bufferNumSamples - offset);
            auto* left = buffer->getWritePointer(0, start);
            auto* right = stereo ? buffer->getWritePointer(1, start) : left;
            if constexpr (std::is_same_v<Processor, processing::Convolution>)
                dsp.convolve(left, right, count);
            for (int i = 0; i < count; ++i)
            {
                float p[std::size(Processor::fields)];
                for (size_t j = 0; j < std::size(p); ++j) p[j] = smooth[j].getNextValue();
                if constexpr (std::is_same_v<Processor, processing::Stereo>)
                    if (!stereo) p[3] = 0;
                processing::Frame dry{left[i], right[i]};
                const auto y = dsp.process(dry, p);
                const auto mix = wet.getNextValue();
                left[i] = std::lerp(dry[0], y[0], mix);
                if (stereo) right[i] = std::lerp(dry[1], y[1], mix);
            }
        }
    }
private:
    Processor dsp;
    int capacity = 1;
    bool firstBlock = true;
    juce::SmoothedValue<float> smooth[std::size(Processor::fields)], wet;
};

struct PluginSlot
{
    te::Plugin::Ptr plugin;
    juce::String path;
    BuiltinInstrument builtinInstrument = BuiltinInstrument::synth;
    BuiltinEffect builtinEffect = BuiltinEffect::none;
    juce::String classUid;
    std::set<std::uint32_t> unavailable;
    juce::String state;
    juce::MemoryBlock initialState;
    std::unique_ptr<PluginWindow> window;
    std::optional<BuiltinInstrument> fallback;
    struct SynthDefaults { float cutoff, attack, release; int filterType; };
    std::optional<SynthDefaults> synthDefaults;
    std::uint32_t triggerPort = 0;

    juce::AudioPluginInstance* instance() const
    {
        if (auto* external = dynamic_cast<te::ExternalPlugin*>(plugin.get()))
            return external->getAudioPluginInstance();
        return nullptr;
    }

    juce::AudioProcessorParameter* externalParameter(std::uint32_t id) const
    {
        if (auto* processor = instance())
            for (auto* p : processor->getParameters())
                if (nativeId(*p) == id && juce::vst3ParameterWritable(*p))
                    return p;
        return nullptr;
    }

    te::AutomatableParameter::Ptr nativeParameter(std::uint32_t index) const
    {
        if (!plugin)
            return {};
        constexpr const char* compressorIds[] = { "threshold", "ratio", "attack", "release", "output gain", "input gain" };
        constexpr const char* eqIds[] = { "Low-pass freq", "Low-pass gain", "Low-pass Q", "Mid freq 1", "Mid gain 1", "Mid Q 1",
            "Mid freq 2", "Mid gain 2", "Mid Q 2", "High-pass freq", "High-pass gain", "High-pass Q" };
        constexpr const char* reverbIds[] = { "room size", "damping", "wet level", "dry level", "width" };
        constexpr const char* delayIds[] = { "time", "feedback", "mix proportion" };
        constexpr const char* chorusIds[] = { "rate", "depth", "width", "mix" };
        if (auto* fx = dynamic_cast<StudioProcessor*>(plugin.get()); fx && index < fx->values.size())
            return fx->values[index];
        if (builtinEffect == BuiltinEffect::dynamicEq && index < std::size(StudioDynamicEQ::ids))
            return plugin->getAutomatableParameterByID(StudioDynamicEQ::ids[index]);
        if (builtinEffect == BuiltinEffect::saturation && index < 2)
            return plugin->getAutomatableParameterByID(index == 0 ? "drive" : "mix");
        constexpr const char* limiterIds[] = { "ceiling", "release" };
        if ((builtinEffect == BuiltinEffect::lowPass || builtinEffect == BuiltinEffect::highPass) && index == 0)
            return plugin->getAutomatableParameterByID("frequency");
        if (builtinEffect == BuiltinEffect::compressor && index < std::size(compressorIds))
            return plugin->getAutomatableParameterByID(compressorIds[index]);
        if (builtinEffect == BuiltinEffect::equaliser && index < std::size(eqIds))
            return plugin->getAutomatableParameterByID(eqIds[index]);
        if (builtinEffect == BuiltinEffect::reverb && index < std::size(reverbIds))
            return plugin->getAutomatableParameterByID(reverbIds[index]);
        if (builtinEffect == BuiltinEffect::delay && index < std::size(delayIds))
            return plugin->getAutomatableParameterByID(delayIds[index]);
        if (builtinEffect == BuiltinEffect::chorus && index < std::size(chorusIds))
            return plugin->getAutomatableParameterByID(chorusIds[index]);
        if (builtinEffect == BuiltinEffect::limiter && index < std::size(limiterIds))
            return plugin->getAutomatableParameterByID(limiterIds[index]);
        return {};
    }
};

struct PluginParameter
{
    juce::AudioProcessorParameter* external = nullptr;
    te::AutomatableParameter::Ptr native;

    explicit operator bool() const { return external || native; }
    float getValue() const
    {
        return external ? external->getValue() : native->valueRange.convertTo0to1(native->getCurrentExplicitValue());
    }
    void setValue(float value) const
    {
        if (external)
            external->setValueNotifyingHost(value);
        else
            native->setNormalisedParameter(value, juce::sendNotificationSync);
    }
};

bool restorePluginState(PluginSlot& slot, const juce::String& state)
{
    if (slot.state == state)
        return true;
    auto* instance = slot.instance();
    if (!instance)
        return false;
    if (state.isEmpty())
    {
        instance->setStateInformation(slot.initialState.getData(), static_cast<int>(slot.initialState.getSize()));
    }
    else
    {
        juce::MemoryOutputStream bytes;
        if (!juce::Base64::convertFromBase64(bytes, state)
            || bytes.getDataSize() > static_cast<size_t>(std::numeric_limits<int>::max()))
            return false;
        instance->setStateInformation(bytes.getData(), static_cast<int>(bytes.getDataSize()));
    }
    slot.state = state;
    return true;
}

struct LevelReader
{
    ~LevelReader() { connect(nullptr); }

    void connect(te::LevelMeasurer* next)
    {
        if (source.get() == next)
            return;
        if (auto* old = source.get())
            old->removeClient(client);
        client.reset();
        source = next;
        if (next)
            next->addClient(client);
    }

    StereoLevel read()
    {
        const auto channels = client.getNumChannelsUsed();
        if (!source.get() || channels == 0)
            return {};
        const auto readChannel = [&](int channel)
        {
            return std::min(1.0f, juce::Decibels::decibelsToGain(client.getAndClearAudioLevel(channel).dB));
        };
        const auto left = readChannel(0);
        return {left, channels > 1 ? readChannel(1) : left};
    }

    juce::WeakReference<te::LevelMeasurer> source;
    te::LevelMeasurer::Client client;
};

struct AutomationLane
{
    AutomationKind kind;
    std::uint32_t slot, parameter;
    std::vector<AutomationPointView> points;

    bool operator==(const AutomationLane&) const = default;
};

struct RuntimeTrack
{
    te::AudioTrack::Ptr track;
    te::VolumeAndPanPlugin* fader = nullptr;
    te::Plugin::Ptr outputGate;
    te::VolumeAndPanPlugin::Ptr muteGate;
    te::AutomatableParameter::Ptr masterGain;
    std::array<bool, 6> automatedMacros{};
    PluginSlot instrument;
    te::Plugin::Ptr macroEq, macroCompressor, macroReverb;
    std::array<std::uint32_t, 6> macros{50, 50, 0, 0, 50, 50};
    std::unordered_map<std::uint32_t, PluginSlot> effects;
    te::Plugin::Ptr auxReturn;
    te::Plugin::Ptr cueSend;
    std::unordered_map<std::uint32_t, te::Plugin::Ptr> sends;
    std::unordered_map<std::uint32_t, RuntimeClip> clips;
    std::unordered_map<std::uint32_t, te::WaveAudioClip::Ptr> audioClips;
    LevelReader level;
    int midiChannel = 0;
    int outputChannel() const { return std::max(1, midiChannel); }
    std::unordered_set<int> previewPitches;
    std::vector<AutomationLane> automation;
    struct AppliedParameter { std::uint32_t value; float baseline; };
    std::unordered_map<std::uint64_t, AppliedParameter> parameters;

    PluginSlot* pluginSlot(std::uint32_t slot)
    {
        if (slot == 0)
            return &instrument;
        auto found = effects.find(slot);
        return found == effects.end() ? nullptr : &found->second;
    }

    PluginParameter parameter(std::uint32_t id, std::uint32_t index)
    {
        auto* slot = pluginSlot(id);
        if (!slot)
            return {};
        if (slot->instance())
            return {slot->externalParameter(index), {}};
        return {nullptr, slot->nativeParameter(index)};
    }

    void resetParameterTracking(std::uint32_t slot)
    {
        std::erase_if(parameters, [slot](const auto& entry) { return (entry.first >> 32) == slot; });
    }

    void stopPreview()
    {
        for (int pitch : previewPitches)
            track->injectLiveMidiMessage(juce::MidiMessage::noteOff(outputChannel(), pitch), {});
        previewPitches.clear();
    }
};

struct DrumSound
{
    int pitch;
    const char* name;
    double duration;
};

bool writeDrumSound(const juce::File& destination, DrumSound drum)
{
    constexpr double sampleRate = 48000;
    juce::AudioBuffer<float> samples(1, static_cast<int>(drum.duration * sampleRate));
    auto* data = samples.getWritePointer(0);
    juce::Random random(drum.pitch);
    double phase = 0.0;
    double previousNoise = 0.0;
    for (int i = 0; i < samples.getNumSamples(); ++i)
    {
        const double time = i / sampleRate;
        const double noise = 2.0 * random.nextFloat() - 1.0;
        double value;
        switch (drum.pitch)
        {
            case 36:
                phase += (52.0 + 105.0 * std::exp(-time * 42.0)) / sampleRate;
                value = 0.9 * std::sin(juce::MathConstants<double>::twoPi * phase) * std::exp(-time * 12.0);
                break;
            case 38:
                value = 0.58 * noise * std::exp(-time * 19.0)
                    + 0.3 * std::sin(juce::MathConstants<double>::twoPi * 174.0 * time) * std::exp(-time * 37.0);
                break;
            case 39:
            {
                const double burst = std::exp(-std::abs(time - 0.011) * 310.0)
                    + 0.75 * std::exp(-std::abs(time - 0.022) * 340.0);
                value = noise * (0.32 * burst + 0.26 * std::exp(-time * 23.0));
                break;
            }
            case 45:
            case 50:
                phase += ((drum.pitch == 45 ? 98.0 : 146.0) + 66.0 * std::exp(-time * 26.0)) / sampleRate;
                value = 0.7 * std::sin(juce::MathConstants<double>::twoPi * phase) * std::exp(-time * 10.0)
                    + 0.12 * noise * std::exp(-time * 77.0);
                break;
            case 46:
                value = 0.28 * (noise - previousNoise) * std::exp(-time * 7.0);
                break;
            case 49:
            case 51:
            {
                const auto metallic = std::sin(2.0 * juce::MathConstants<double>::pi * 4471.0 * time)
                    + 0.66 * std::sin(2.0 * juce::MathConstants<double>::pi * 6083.0 * time);
                value = drum.pitch == 49
                    ? (0.19 * (noise - previousNoise) + 0.055 * metallic) * std::exp(-time * 4.0)
                    : 0.084 * metallic * std::exp(-time * 5.5) + 0.17 * noise * std::exp(-time * 55.0);
                break;
            }
            default:
                value = 0.34 * (noise - previousNoise) * std::exp(-time * 39.0);
                break;
        }
        previousNoise = noise;
        const double fade = std::min({1.0, time / 0.001, (drum.duration - time) / 0.012});
        data[i] = static_cast<float>(value * fade);
    }

    juce::TemporaryFile temporary(destination);
    juce::WavAudioFormat format;
    std::unique_ptr<juce::AudioFormatWriter> writer(te::AudioFileUtils::createWriterFor(
        &format, temporary.getFile(), sampleRate, 1, 16, {}, 0));
    if (!writer || !writer->writeFromAudioSampleBuffer(samples, 0, samples.getNumSamples()) || !writer->flush())
        return false;
    writer.reset();
    return temporary.overwriteTargetFileWithTemporary() || destination.existsAsFile();
}

class DrumKitPlugin final : public te::SamplerPlugin
{
public:
    static constexpr const char* xmlTypeName = "barstride_drum_kit";

    explicit DrumKitPlugin(te::PluginCreationInfo info) : SamplerPlugin(info)
    {
        drumMidi.reserve(512);
    }

    juce::String getPluginType() override { return xmlTypeName; }

    void applyToBuffer(const te::PluginRenderContext& context) override
    {
        const auto* input = context.bufferForMidiMessages;
        if (!input || input->isEmpty())
        {
            SamplerPlugin::applyToBuffer(context);
            return;
        }
        drumMidi.clear();
        drumMidi.isAllNotesOff = input->isAllNotesOff;
        // 开镲自然衰减。闭镲事件在音频图内切尾，覆盖跨片段与实时试奏。
        const te::MidiMessageWithSource* closedHat = nullptr;
        const auto choke = [&]
        {
            drumMidi.addMidiMessage(juce::MidiMessage::noteOff(closedHat->getChannel(), 46),
                                    closedHat->getTimeStamp(), closedHat->mpeSourceID);
            closedHat = nullptr;
        };
        for (const auto& message : *input)
        {
            if (closedHat && closedHat->getTimeStamp() != message.getTimeStamp())
                choke();
            if (message.isNoteOff() && message.getNoteNumber() == 46)
                continue;
            drumMidi.add(message);
            if (message.isNoteOn() && message.getNoteNumber() == 42)
                closedHat = &message;
        }
        if (closedHat)
            choke();
        auto drumContext = context;
        drumContext.bufferForMidiMessages = &drumMidi;
        SamplerPlugin::applyToBuffer(drumContext);
    }

private:
    te::MidiMessageArray drumMidi;
};

te::Plugin::Ptr createDrumKit(te::Edit& edit)
{
    constexpr std::array drums{DrumSound{36, "Kick", 0.35}, DrumSound{38, "Snare", 0.25}, DrumSound{39, "Clap", 0.20},
        DrumSound{42, "Closed Hi-Hat", 0.15}, DrumSound{45, "Low Tom", 0.37}, DrumSound{46, "Open Hi-Hat", 0.52},
        DrumSound{49, "Crash", 0.88}, DrumSound{50, "High Tom", 0.30}, DrumSound{51, "Ride", 0.66}};
    const auto directory = edit.engine.getTemporaryFileManager().getTempDirectory().getChildFile("BarStride Drum Kit 1");
    if (directory.createDirectory().failed())
        return {};
    auto plugin = edit.getPluginCache().createNewPlugin(DrumKitPlugin::xmlTypeName, {});
    auto* sampler = dynamic_cast<te::SamplerPlugin*>(plugin.get());
    if (!sampler)
        return {};
    for (int i = 0; i < static_cast<int>(drums.size()); ++i)
    {
        const auto& drum = drums[i];
        const auto path = directory.getChildFile(juce::String(drum.pitch) + ".wav");
        if ((!path.existsAsFile() && !writeDrumSound(path, drum))
            || sampler->addSound(path.getFullPathName(), drum.name, 0.0, 0.0, 0.0f).isNotEmpty())
            return {};
        sampler->setSoundParams(i, drum.pitch, drum.pitch, drum.pitch);
        sampler->setSoundOpenEnded(i, drum.pitch != 46);
    }
    sampler->handleUpdateNowIfNeeded();
    for (int i = 0; i < sampler->getNumSounds(); ++i)
        if (!sampler->getSoundFile(i).isValid())
            return {};
    return plugin;
}

te::Plugin::Ptr createSynth(te::Edit& edit, BuiltinInstrument builtin)
{
    auto plugin = edit.getPluginCache().createNewPlugin(te::FourOscPlugin::xmlTypeName, {});
    auto* synth = dynamic_cast<te::FourOscPlugin*>(plugin.get());
    if (builtin == BuiltinInstrument::synth || !synth)
        return synth ? plugin : te::Plugin::Ptr{};

    // 波形编号来自 Tracktion Oscillator，滤波截止以 MIDI 音号表示。
    constexpr int sine = 1, square = 2, saw = 3, triangle = 4;
    struct Preset
    {
        int wave, secondWave, secondTune;
        float secondGain, attack, decay, sustain, release, cutoff, gain;
        float secondCents = 0, sweepSemitones = 0, sweepAttack = 0, sweepDecay = 0, resonance = 0;
    };
    const Preset preset = [&]() -> Preset {
        switch (builtin)
        {
            case BuiltinInstrument::brightLead:   return {saw, square, 0, -15, 0.012f, 0.13f, 72, 0.09f, 108, -12};
            case BuiltinInstrument::electricKeys: return {sine, triangle, 12, -13, 0.003f, 0.57f, 11, 0.15f, 111, -8};
            case BuiltinInstrument::subBass:      return {sine, triangle, 12, -19, 0.009f, 0.16f, 85, 0.06f, 84, -7};
            case BuiltinInstrument::warmPad:      return {triangle, saw, 0, -18, 0.28f, 0.58f, 64, 0.68f, 89, -13};
            case BuiltinInstrument::softPluck:    return {triangle, sine, 12, -15, 0.002f, 0.20f, 2, 0.13f, 101, -9};
            case BuiltinInstrument::organ:        return {sine, sine, 19, -9, 0.015f, 0.08f, 100, 0.09f, 115, -10};
            case BuiltinInstrument::stackedSaw:   return {saw, saw, 0, -7, 0.018f, 0.22f, 78, 0.17f, 112, -13, 9};
            case BuiltinInstrument::pulseArp:     return {square, triangle, 12, -10, 0.002f, 0.11f, 0, 0.04f, 88, -11, 0, 31, 0.002f, 0.08f, 24};
            case BuiltinInstrument::reeseBass:    return {saw, saw, 0, -3, 0.016f, 0.36f, 88, 0.08f, 79, -9, 18, 16, 0.14f, 0.63f, 18};
            case BuiltinInstrument::deepSub:      return {sine, sine, 12, -25, 0.022f, 0.42f, 95, 0.11f, 62, -6};
            case BuiltinInstrument::garagePluck:  return {triangle, square, 0, -8, 0.003f, 0.29f, 5, 0.08f, 67, -8, 0, 47, 0.003f, 0.17f, 50};
            case BuiltinInstrument::glassBell:    return {sine, sine, 30, -12, 0.002f, 1.65f, 0, 0.82f, 124, -10, 38};
            case BuiltinInstrument::grainVeil:    return {triangle, square, 19, -13, 0.41f, 0.73f, 69, 1.12f, 78, -11, -32, 27, 0.84f, 0.70f, 42};
            case BuiltinInstrument::airPad:       return {triangle, saw, 12, -12, 0.57f, 0.81f, 84, 1.48f, 97, -12, 7, 15, 0.66f, 0.91f, 8};
            case BuiltinInstrument::filterRise:   return {saw, saw, 12, -9, 1.12f, 0.45f, 80, 0.16f, 54, -12, 12, 71, 1.32f, 0.83f, 64};
            case BuiltinInstrument::chordStab:    return {saw, square, -12, -12, 0.006f, 0.23f, 8, 0.07f, 77, -13, -5, 36, 0.011f, 0.19f, 28};
            case BuiltinInstrument::liquidKeys:   return {sine, triangle, 19, -11, 0.033f, 1.23f, 26, 0.45f, 86, -10, 4, 28, 0.018f, 0.56f, 9};
            case BuiltinInstrument::downSweep:    return {square, saw, 7, -5, 0.008f, 1.31f, 0, 0.49f, 48, -14, -11, 79, 0.008f, 1.13f, 69};
            default:                             return {};
        }
    }();
    if (preset.wave == 0)
        return {};
    const auto set = [](const auto& parameter, float value) { parameter->setParameter(value, juce::sendNotificationSync); };
    synth->oscParams[0]->waveShapeValue = preset.wave;
    synth->oscParams[1]->waveShapeValue = preset.secondWave;
    set(synth->oscParams[1]->tune, static_cast<float>(preset.secondTune));
    set(synth->oscParams[1]->level, preset.secondGain);
    set(synth->oscParams[1]->fineTune, preset.secondCents);
    if (builtin == BuiltinInstrument::stackedSaw || builtin == BuiltinInstrument::airPad)
    {
        synth->oscParams[2]->waveShapeValue = saw;
        set(synth->oscParams[2]->tune, static_cast<float>(preset.secondTune));
        set(synth->oscParams[2]->fineTune, -preset.secondCents);
        set(synth->oscParams[2]->level, preset.secondGain);
        set(synth->oscParams[1]->pan, -0.63f);
        set(synth->oscParams[2]->pan, 0.63f);
    }
    if (builtin == BuiltinInstrument::pulseArp)
        set(synth->oscParams[0]->pulseWidth, 0.21f);
    if (preset.sweepSemitones != 0)
    {
        // FourOsc 的滤波包络满量程为 137 个半音。
        set(synth->filterAmount, preset.sweepSemitones / 137.0f);
        set(synth->filterAttack, preset.sweepAttack);
        set(synth->filterDecay, preset.sweepDecay);
        set(synth->filterSustain, 0);
        set(synth->filterRelease, preset.release);
        set(synth->filterResonance, preset.resonance);
    }
    set(synth->ampAttack, preset.attack);
    set(synth->ampDecay, preset.decay);
    set(synth->ampSustain, preset.sustain);
    set(synth->ampRelease, preset.release);
    synth->filterTypeValue = 1;
    set(synth->filterFreq, preset.cutoff);
    set(synth->masterLevel, preset.gain);
    if (builtin == BuiltinInstrument::subBass || builtin == BuiltinInstrument::deepSub
        || builtin == BuiltinInstrument::reeseBass)
        synth->voiceModeValue = 0;
    return plugin;
}

bool portableSfz(const juce::File& file)
{
    auto root = fs::u8path(file.getFullPathName().toRawUTF8());
    std::error_code error;
    root = fs::canonical(root, error);
    if (error)
        return false;
    auto folder = root.parent_path();
    struct Assets final : sfz::ParserListener
    {
        explicit Assets(fs::path folder) : folder(std::move(folder)) {}
        bool contains(const fs::path& path) const
        {
            std::error_code error;
            const auto full = fs::canonical(path, error);
            if (error)
                return false;
            const auto relative = full.lexically_relative(folder);
            return !relative.empty() && !relative.is_absolute() && *relative.begin() != "..";
        }
        void onParseHeader(const sfz::SourceRange&, const std::string& header) override
        {
            if (header == "control")
                prefix.clear();
        }
        void onParseOpcode(const sfz::SourceRange&, const sfz::SourceRange&, const std::string& name, const std::string& value) override
        {
            if (name != "default_path" && name != "sample")
                return;
            const auto text = juce::String::fromUTF8(value.c_str()).trim().replaceCharacter('\\', '/');
            if (name == "default_path")
            {
                prefix = text;
                return;
            }
            if (text.isEmpty() || text.startsWithChar('*'))
                return;
            const auto path = fs::u8path((prefix + text).toRawUTF8());
            valid = valid && !path.has_root_path() && contains(folder / path);
        }
        fs::path folder;
        juce::String prefix;
        bool valid = true;
    } assets(folder);
    sfz::Parser parser;
    parser.setListener(&assets);
    parser.parseFile(root);
    return assets.valid && parser.getErrorCount() == 0
        && std::ranges::all_of(parser.getIncludedFiles(), [&](const std::string& entry) { return assets.contains(fs::u8path(entry)); });
}

using SampleSynth = std::unique_ptr<sfizz_synth_t, decltype(&sfizz_free)>;
using SampleBank = std::map<BuiltinInstrument, std::vector<SampleSynth>>;

class SfzInstrument final : public te::Plugin
{
public:
    static constexpr const char* xmlTypeName = "barstride_sfz";
    explicit SfzInstrument(te::PluginCreationInfo info) : Plugin(info) {}
    ~SfzInstrument() override { notifyListenersOfDeletion(); }

    juce::String getName() const override { return "BarStride SFZ"; }
    juce::String getSelectableDescription() override { return getName(); }
    juce::String getPluginType() override { return xmlTypeName; }
    bool isSynth() override { return true; }
    bool takesMidiInput() override { return true; }
    bool producesAudioWhenNoAudioInput() override { return true; }
    bool noTail() override { return false; }
    int getNumOutputChannelsGivenInputs(int) override { return 2; }

    void adopt(SampleSynth prepared) { synth = std::move(prepared); }

    bool load(const juce::File& file, std::optional<std::size_t> sampleCount)
    {
        return loadSamples(synth.get(), file, sampleCount);
    }

    static bool loadSamples(sfizz_synth_t* sampler, const juce::File& file, std::optional<std::size_t> sampleCount)
    {
        if (!sampler || !file.existsAsFile())
            return false;
        // 出厂采样在控制线程读入，实时播放不等待文件流。
        sfizz_set_preload_size(sampler, 1U << 20);
        if (!sfizz_load_file(sampler, file.getFullPathName().toRawUTF8()))
            return false;
        return sampleCount ? sfizz_get_num_preloaded_samples(sampler) == *sampleCount
                           : sfizz_get_num_regions(sampler) > 0;
    }

    void initialise(const te::PluginInitialisationInfo& info) override
    {
        rate = info.sampleRate;
        sfizz_set_sample_rate(synth.get(), static_cast<float>(rate));
        sfizz_set_samples_per_block(synth.get(), blockSize);
        reset();
    }

    void deinitialise() override { reset(); }
    void reset() override { silence.store(true); }
    void midiPanic() override { reset(); }

    void applyToBuffer(const te::PluginRenderContext& context) override
    {
        auto* buffer = context.destBuffer;
        if (!buffer || buffer->getNumChannels() == 0)
            return;
        const auto* midi = context.bufferForMidiMessages;
        const auto channels = std::min(2, buffer->getNumChannels());
        const auto start = context.editTime.getStart();
        const bool jumped = context.isPlaying && lastEnd && std::abs((start - *lastEnd).inSeconds()) > 1.5 / rate;
        lastEnd = context.isPlaying ? std::optional(context.editTime.getEnd()) : std::nullopt;
        if (silence.exchange(false) || jumped || (midi && midi->isAllNotesOff))
        {
            sfizz_all_sound_off(synth.get());
            sfizz_send_cc(synth.get(), 0, 64, 0);
            sfizz_send_cc(synth.get(), 0, 67, 0);
            sfizz_send_cc(synth.get(), 0, 1, 0);
            sfizz_send_cc(synth.get(), 0, 11, 127);
            sfizz_send_pitch_wheel(synth.get(), 0, 0);
        }
        int messageIndex = 0;
        for (int base = 0; base < context.bufferNumSamples; base += blockSize)
        {
            const int frames = std::min(blockSize, context.bufferNumSamples - base);
            for (; midi && messageIndex < midi->size(); ++messageIndex)
            {
                const auto& event = (*midi)[messageIndex];
                const auto offset = std::clamp(juce::roundToInt(event.getTimeStamp() * rate), 0, context.bufferNumSamples - 1);
                if (offset >= base + frames)
                    break;
                const auto delay = offset - base;
                if (event.isNoteOn())
                    sfizz_send_note_on(synth.get(), delay, event.getNoteNumber(), event.getVelocity());
                else if (event.isNoteOff())
                    sfizz_send_note_off(synth.get(), delay, event.getNoteNumber(), event.getVelocity());
                else if (event.isController())
                    sfizz_send_cc(synth.get(), delay, event.getControllerNumber(), event.getControllerValue());
                else if (event.isPitchWheel())
                    sfizz_send_pitch_wheel(synth.get(), delay, event.getPitchWheelValue() - 8192);
            }
            auto* left = buffer->getWritePointer(0, context.bufferStartSample + base);
            float* stereo[] = {left, channels == 2 ? buffer->getWritePointer(1, context.bufferStartSample + base) : right.data()};
            sfizz_render_block(synth.get(), stereo, 2, frames);
        }
    }

private:
    static constexpr int blockSize = 1024;
    SampleSynth synth{sfizz_create_synth(), sfizz_free};
    std::array<float, blockSize> right{};
    std::atomic_bool silence{true};
    double rate = 48000.0;
    std::optional<tracktion::TimePosition> lastEnd;
};

struct FactorySfz
{
    const char* file = nullptr;
    std::size_t samples = 0;
};

FactorySfz factorySfz(BuiltinInstrument instrument)
{
    switch (instrument)
    {
#define BARSTRIDE_SFZ(cpp, rust, file, samples) case BuiltinInstrument::cpp: return {file, samples};
#include "../../assets/instruments/factory_sfz.inc"
#undef BARSTRIDE_SFZ
        default: return {};
    }
}

extern "C" __declspec(dllexport) std::uint32_t ma_check_factory_samples(std::uint32_t builtin, const wchar_t* path) noexcept
{
    try
    {
        const auto spec = factorySfz(static_cast<BuiltinInstrument>(builtin));
        if (!spec.file) return 0;
        std::unique_ptr<sfizz_synth_t, decltype(&sfizz_free)> sampler{sfizz_create_synth(), sfizz_free};
        return SfzInstrument::loadSamples(sampler.get(), juce::File(juce::String(path)), spec.samples) ? 1 : 0;
    }
    catch (...) { return 0; }
}

class StudioDelay : public te::DelayPlugin
{
public:
    static constexpr auto xmlTypeName = "barstride_delay";
    explicit StudioDelay(te::PluginCreationInfo info) : DelayPlugin(info)
    {
        time = addParam("time", "Delay time", {1.0f, maxLength, 1.0f},
                        [](float value) { return juce::String(juce::roundToInt(value)) + " ms"; },
                        [](const juce::String& text) { return text.getFloatValue(); });
        time->attachToCurrentValue(lengthMs);
    }

    ~StudioDelay() override { time->detachFromCurrentValue(); }
    juce::String getPluginType() override { return xmlTypeName; }

    void initialise(const te::PluginInitialisationInfo& info) override
    {
        // 第一次分配足够的延迟缓冲，使拖动延迟时间无需在回调线程重新分配。
        const auto length = lengthMs.get();
        lengthMs = static_cast<int>(maxLength);
        DelayPlugin::initialise(info);
        lengthMs = length;
    }

private:
    static constexpr float maxLength = 1000.0f;
    te::AutomatableParameter::Ptr time;
};

class StudioChorus : public te::ChorusPlugin
{
public:
    static constexpr auto xmlTypeName = "barstride_chorus";
    explicit StudioChorus(te::PluginCreationInfo info) : ChorusPlugin(info)
    {
        rate = addParam("rate", "Rate", {0.1f, 8.0f});
        depth = addParam("depth", "Depth", {0.0f, maxDepth});
        stereo = addParam("width", "Width", {0.0f, 1.0f});
        mix = addParam("mix", "Mix", {0.0f, 1.0f});
        rate->attachToCurrentValue(speedHz);
        depth->attachToCurrentValue(depthMs);
        stereo->attachToCurrentValue(width);
        mix->attachToCurrentValue(mixProportion);
    }

    ~StudioChorus() override
    {
        rate->detachFromCurrentValue();
        depth->detachFromCurrentValue();
        stereo->detachFromCurrentValue();
        mix->detachFromCurrentValue();
    }

    juce::String getPluginType() override { return xmlTypeName; }

    void initialise(const te::PluginInitialisationInfo& info) override
    {
        const auto value = depthMs.get();
        depthMs = maxDepth;
        ChorusPlugin::initialise(info);
        depthMs = value;
    }

private:
    static constexpr float maxDepth = 12.0f;
    te::AutomatableParameter::Ptr rate, depth, stereo, mix;
};

class StudioSaturation : public te::Plugin
{
public:
    explicit StudioSaturation(te::PluginCreationInfo info) : Plugin(info)
    {
        drive = addParam("drive", "Drive", {0.0f, 24.0f},
            [](float v) { return juce::String(v, 1) + " dB"; },
            [](const juce::String& s) { return s.getFloatValue(); });
        wet = addParam("mix", "Mix", {0.0f, 100.0f},
            [](float v) { return juce::String(v, 1) + " %"; },
            [](const juce::String& s) { return s.getFloatValue(); });
        drive->setParameter(6.0f, juce::dontSendNotification);
        wet->setParameter(35.0f, juce::dontSendNotification);
    }
    ~StudioSaturation() override { notifyListenersOfDeletion(); }
    juce::String getName() const override { return "Saturation"; }
    juce::String getSelectableDescription() override { return getName(); }
    void initialise(const te::PluginInitialisationInfo& info) override
    {
        gain.reset(info.sampleRate, 0.005);
        mix.reset(info.sampleRate, 0.005);
        reset();
    }
    void deinitialise() override {}
    void reset() override
    {
        gain.setCurrentAndTargetValue(juce::Decibels::decibelsToGain(drive->getCurrentValue()));
        mix.setCurrentAndTargetValue(wet->getCurrentValue() * 0.01f);
    }
    void applyToBuffer(const te::PluginRenderContext& context) override
    {
        auto* buffer = context.destBuffer;
        if (!buffer) return;
        gain.setTargetValue(juce::Decibels::decibelsToGain(drive->getCurrentValue()));
        mix.setTargetValue(wet->getCurrentValue() * 0.01f);
        auto* const* output = buffer->getArrayOfWritePointers();
        for (int i = context.bufferStartSample; i < context.bufferStartSample + context.bufferNumSamples; ++i)
        {
            const float k = gain.getNextValue(), amount = mix.getNextValue();
            for (int c = 0; c < buffer->getNumChannels(); ++c)
            {
                float& x = output[c][i];
                x += amount * (std::tanh(k * x) / k - x);
            }
        }
    }
private:
    te::AutomatableParameter::Ptr drive, wet;
    juce::SmoothedValue<float> gain, mix;
};

class StudioLimiter : public te::Plugin
{
public:
    static constexpr auto xmlTypeName = "barstride_limiter";
    explicit StudioLimiter(te::PluginCreationInfo info) : Plugin(info)
    {
        ceiling = addParam("ceiling", "Ceiling", {-24.0f, 0.0f},
            [](float value) { return juce::String(value, 1) + " dBFS"; },
            [](const juce::String& text) { return text.getFloatValue(); });
        release = addParam("release", "Release", {20.0f, 500.0f},
            [](float value) { return juce::String(juce::roundToInt(value)) + " ms"; },
            [](const juce::String& text) { return text.getFloatValue(); });
        ceiling->setParameter(-1.0f, juce::dontSendNotification);
        release->setParameter(80.0f, juce::dontSendNotification);
    }

    ~StudioLimiter() override { notifyListenersOfDeletion(); }
    juce::String getName() const override { return "Limiter"; }
    juce::String getSelectableDescription() override { return getName(); }
    juce::String getPluginType() override { return xmlTypeName; }
    void initialise(const te::PluginInitialisationInfo& info) override { rate = info.sampleRate; reset(); }
    void deinitialise() override {}
    void reset() override { reduction = 1.0f; }

    void applyToBuffer(const te::PluginRenderContext& context) override
    {
        auto* buffer = context.destBuffer;
        if (!buffer || buffer->getNumChannels() == 0)
            return;
        const auto limit = juce::Decibels::decibelsToGain(ceiling->getCurrentValue());
        const auto recovery = static_cast<float>(-std::expm1(-1000.0 / (rate * release->getCurrentValue())));
        const auto channels = buffer->getNumChannels();
        auto* const* output = buffer->getArrayOfWritePointers();
        const auto end = context.bufferStartSample + context.bufferNumSamples;
        for (auto i = context.bufferStartSample; i < end; ++i)
        {
            float peak = 0.0f;
            for (int channel = 0; channel < channels; ++channel)
                peak = std::max(peak, std::abs(output[channel][i]));
            const auto target = peak > limit ? limit / peak : 1.0f;
            reduction = std::min(target, reduction + (1.0f - reduction) * recovery);
            for (int channel = 0; channel < channels; ++channel)
                output[channel][i] *= reduction;
        }
    }

private:
    te::AutomatableParameter::Ptr ceiling, release;
    double rate = 48000.0;
    float reduction = 1.0f;
};

template<typename Effect, BuiltinEffect type>
class Bypassable final : public Effect
{
public:
    static inline const juce::String xmlTypeName = "barstride_fx_" + juce::String(static_cast<int>(type));
    explicit Bypassable(te::PluginCreationInfo info) : Effect(info)
    {
        bypass = this->addParam("barstride_bypass", "Bypass", {0.0f, 1.0f});
        bypass->setParameter(0.0f, juce::dontSendNotification);
    }

    juce::String getPluginType() override { return xmlTypeName; }
    void applyToBuffer(const te::PluginRenderContext& context) override
    {
        if constexpr (type == BuiltinEffect::dynamicEq || std::is_base_of_v<StudioProcessor, Effect>)
        {
            this->bypassed = bypass->getCurrentValue() >= 0.5f;
            Effect::applyToBuffer(context);
        }
        else if (bypass->getCurrentValue() < 0.5f)
            Effect::applyToBuffer(context);
    }
private:
    te::AutomatableParameter::Ptr bypass;
};

class StudioMasterOutput final : public te::Plugin
{
public:
    static constexpr auto xmlTypeName = "barstride_master_output";
    explicit StudioMasterOutput(te::PluginCreationInfo info) : Plugin(info)
    {
        gain = addParam("master_gain", "Master Gain", {0.0f, 1.0f});
        setGain(0.0f);
    }
    ~StudioMasterOutput() override { notifyListenersOfDeletion(); }
    juce::String getName() const override { return "Master Output"; }
    juce::String getSelectableDescription() override { return getName(); }
    juce::String getPluginType() override { return xmlTypeName; }
    void deinitialise() override {}

    void initialise(const te::PluginInitialisationInfo& info) override
    {
        const auto rate = info.sampleRate;
        bucketSize = std::max(1, juce::roundToInt(rate * 0.1));
        holdFrames = std::max(1, juce::roundToInt(rate * 2.0));
        // BS.1770 的 K 加权系数按设备采样率计算，包括 44.1 kHz 和 48 kHz。
        const auto tanAt = [rate](double frequency) { return std::tan(juce::MathConstants<double>::pi * frequency / rate); };
        const auto shelfK = tanAt(1681.974450955533);
        const auto vh = std::pow(10.0, 3.999843853973347 / 20.0);
        const auto vb = std::pow(vh, 0.4996667741545416);
        const auto q = 0.7071752369554196;
        const auto shelfK2 = shelfK * shelfK;
        const auto denom = 1 + shelfK / q + shelfK2;
        shelf = {(vh + vb * shelfK / q + shelfK2) / denom, 2 * (shelfK2 - vh) / denom,
                 (vh - vb * shelfK / q + shelfK2) / denom, 2 * (shelfK2 - 1) / denom,
                 (1 - shelfK / q + shelfK2) / denom};
        const auto hpK = tanAt(38.13547087602444);
        const auto hpK2 = hpK * hpK;
        const auto hpQ = 0.5003270373238773;
        const auto hpDenom = 1 + hpK / hpQ + hpK2;
        highPass = {1.0, -2.0, 1.0, 2 * (hpK2 - 1) / hpDenom, (1 - hpK / hpQ + hpK2) / hpDenom};
        reset();
    }

    void reset() override { clearRequested.store(true, std::memory_order_relaxed); }
    te::AutomatableParameter::Ptr gain;
    void setGain(float db) { gain->setParameter(te::decibelsToVolumeFaderPosition(db), juce::dontSendNotification); }
    MasterMeter read() const
    {
        return {lufs.load(std::memory_order_relaxed), holds[0].load(std::memory_order_relaxed),
                holds[1].load(std::memory_order_relaxed)};
    }

    void applyToBuffer(const te::PluginRenderContext& context) override
    {
        auto* buffer = context.destBuffer;
        if (!buffer || buffer->getNumChannels() == 0)
            return;
        const auto amplitude = te::volumeFaderPositionToGain(gain->getCurrentValue());
        buffer->applyGain(context.bufferStartSample, context.bufferNumSamples, amplitude);
        if (!measure)
            return;
        if (clearRequested.exchange(false, std::memory_order_relaxed))
        {
            states = {};
            energy = {};
            peak = {};
            remaining = {};
            bucket = bucketFrames = bucketsReady = 0;
            lufs.store(-std::numeric_limits<float>::infinity(), std::memory_order_relaxed);
        }
        const auto* left = buffer->getReadPointer(0, context.bufferStartSample);
        const auto* right = buffer->getNumChannels() > 1 ? buffer->getReadPointer(1, context.bufferStartSample) : nullptr;
        for (int i = 0; i < context.bufferNumSamples; ++i)
        {
            const std::array<float, 2> samples{left[i], right ? right[i] : 0.0f};
            for (size_t c = 0; c < samples.size(); ++c)
            {
                const auto magnitude = std::abs(samples[c]);
                if (--remaining[c] <= 0 || magnitude > peak[c])
                {
                    peak[c] = magnitude;
                    remaining[c] = holdFrames;
                }
                const auto shaped = states[c][1].filter(highPass, states[c][0].filter(shelf, samples[c]));
                energy[bucket] += shaped * shaped;
            }
            if (++bucketFrames == bucketSize)
            {
                if (++bucketsReady >= static_cast<int>(energy.size()))
                {
                    bucketsReady = static_cast<int>(energy.size());
                    const auto mean = (energy[0] + energy[1] + energy[2] + energy[3]) / (4.0 * bucketSize);
                    lufs.store(mean > 0.0 ? static_cast<float>(-0.691 + 10.0 * std::log10(mean)) :
                        -std::numeric_limits<float>::infinity(), std::memory_order_relaxed);
                }
                bucket = (bucket + 1) % energy.size();
                energy[bucket] = 0.0;
                bucketFrames = 0;
            }
        }
        for (size_t c = 0; c < peak.size(); ++c)
            holds[c].store(peak[c], std::memory_order_relaxed);
    }

    bool measure = false;

private:
    using Coefficients = std::array<double, 5>;
    struct Biquad
    {
        double delay1 = 0.0, delay2 = 0.0;
        double filter(const Coefficients& c, double x)
        {
            const auto y = c[0] * x + delay1;
            delay1 = c[1] * x - c[3] * y + delay2;
            delay2 = c[2] * x - c[4] * y;
            return y;
        }
    };
    Coefficients shelf{}, highPass{};
    std::array<std::array<Biquad, 2>, 2> states;
    std::array<double, 4> energy{};
    size_t bucket = 0;
    int bucketFrames = 0, bucketSize = 4800, bucketsReady = 0, holdFrames = 96000;
    std::array<int, 2> remaining{};
    std::array<float, 2> peak{};
    std::array<std::atomic<float>, 2> holds{};
    std::atomic<float> lufs{-std::numeric_limits<float>::infinity()};
    std::atomic_bool clearRequested{true};
};

static juce::File factoryFile(const juce::File& factory, FactorySfz spec)
{
    auto file = factory.getChildFile(spec.file);
    if (!file.existsAsFile())
    {
        const auto runtime = juce::File::getSpecialLocation(juce::File::currentExecutableFile).getParentDirectory();
        if (runtime.getChildFile("runtime-manifest.json").existsAsFile())
            file = runtime.getChildFile("instruments").getChildFile(spec.file);
    }
    return file;
}

te::Plugin::Ptr createPlugin(te::Edit& edit, const juce::File& factory, const juce::String& path, bool instrument,
                            BuiltinInstrument builtin, BuiltinEffect effect,
                            std::optional<BuiltinInstrument>& fallback, const juce::String& classUid = {}, SampleBank* prepared = nullptr)
{
    if (path.isEmpty())
    {
        if (!instrument)
        {
            if (effect == BuiltinEffect::lowPass || effect == BuiltinEffect::highPass)
            {
                auto plugin = edit.getPluginCache().createNewPlugin(Bypassable<te::LowPassPlugin, BuiltinEffect::lowPass>::xmlTypeName, {});
                if (auto* filter = dynamic_cast<te::LowPassPlugin*>(plugin.get()); filter && effect == BuiltinEffect::highPass)
                {
                    filter->mode = "highpass";
                    filter->frequency->setParameter(100.0f, juce::sendNotificationSync);
                }
                return plugin;
            }
            if (effect == BuiltinEffect::compressor)
                return edit.getPluginCache().createNewPlugin(Bypassable<te::CompressorPlugin, BuiltinEffect::compressor>::xmlTypeName, {});
            if (effect == BuiltinEffect::equaliser)
                return edit.getPluginCache().createNewPlugin(Bypassable<te::EqualiserPlugin, BuiltinEffect::equaliser>::xmlTypeName, {});
            if (effect == BuiltinEffect::reverb)
                return edit.getPluginCache().createNewPlugin(Bypassable<te::ReverbPlugin, BuiltinEffect::reverb>::xmlTypeName, {});
            if (effect == BuiltinEffect::delay)
                return edit.getPluginCache().createNewPlugin(Bypassable<StudioDelay, BuiltinEffect::delay>::xmlTypeName, {});
            if (effect == BuiltinEffect::chorus)
                return edit.getPluginCache().createNewPlugin(Bypassable<StudioChorus, BuiltinEffect::chorus>::xmlTypeName, {});
            if (effect == BuiltinEffect::saturation)
                return edit.getPluginCache().createNewPlugin(Bypassable<StudioSaturation, BuiltinEffect::saturation>::xmlTypeName, {});
            if (effect == BuiltinEffect::dynamicEq)
                return edit.getPluginCache().createNewPlugin(Bypassable<StudioDynamicEQ, BuiltinEffect::dynamicEq>::xmlTypeName, {});
            if (effect == BuiltinEffect::limiter)
                return edit.getPluginCache().createNewPlugin(Bypassable<StudioLimiter, BuiltinEffect::limiter>::xmlTypeName, {});
            if (effect >= BuiltinEffect::multibandCompressor && effect <= BuiltinEffect::mastering)
                return edit.getPluginCache().createNewPlugin("barstride_fx_" + juce::String(static_cast<int>(effect)), {});
            return {};
        }
        if (builtin == BuiltinInstrument::drumKit)
            return createDrumKit(edit);
        if (const auto sfz = factorySfz(builtin); sfz.file)
        {
            const auto file = factoryFile(factory, sfz);
            if (file.existsAsFile())
            {
                auto plugin = edit.getPluginCache().createNewPlugin(SfzInstrument::xmlTypeName, {});
                if (auto* node = dynamic_cast<SfzInstrument*>(plugin.get()))
                {
                    if (prepared && prepared->contains(builtin) && !prepared->at(builtin).empty())
                    {
                        auto& group = prepared->at(builtin);
                        node->adopt(std::move(group.back()));
                        group.pop_back();
                        return plugin;
                    }
                    if (node->load(file, sfz.samples)) return plugin;
                }
            }
            switch (builtin)
            {
                case BuiltinInstrument::foundKit:
                case BuiltinInstrument::shakerKit:
                case BuiltinInstrument::circuitKit:
                case BuiltinInstrument::driveKit:
                case BuiltinInstrument::pulseKit:
                case BuiltinInstrument::acousticDrums: fallback = BuiltinInstrument::drumKit; break;
                case BuiltinInstrument::electricBass: fallback = BuiltinInstrument::subBass; break;
                case BuiltinInstrument::piano: fallback = BuiltinInstrument::electricKeys; break;
                case BuiltinInstrument::classicalGuitar: fallback = BuiltinInstrument::softPluck; break;
                case BuiltinInstrument::soloViolin: fallback = BuiltinInstrument::warmPad; break;
                default: fallback = BuiltinInstrument::synth; break;
            }
            builtin = *fallback;
            if (builtin == BuiltinInstrument::drumKit)
                return createDrumKit(edit);
        }
        return createSynth(edit, builtin);
    }

    if (instrument && path.endsWithIgnoreCase(".sfz"))
    {
        auto plugin = edit.getPluginCache().createNewPlugin(SfzInstrument::xmlTypeName, {});
        if (auto* node = dynamic_cast<SfzInstrument*>(plugin.get()); node && (builtin == BuiltinInstrument::customDrums || portableSfz(juce::File(path)))
            && node->load(juce::File(path), std::nullopt))
            return plugin;
        return {};
    }
    if (classUid.isEmpty() || !juce::File(path).exists())
        return {};
    juce::VST3PluginFormat format;
    juce::OwnedArray<juce::PluginDescription> descriptions;
    format.findAllTypesForFile(descriptions, path);
    const auto found = std::find_if(descriptions.begin(), descriptions.end(), [&](const auto* desc)
    {
        return desc->isInstrument == instrument && desc->vst3ClassUid == classUid;
    });
    if (found == descriptions.end())
        return {};
    edit.engine.getPluginManager().knownPluginList.addType(**found);
    auto plugin = edit.getPluginCache().createNewPlugin(te::ExternalPlugin::xmlTypeName, **found);
    auto* external = dynamic_cast<te::ExternalPlugin*>(plugin.get());
    if (auto* instance = external ? external->getAudioPluginInstance() : nullptr)
        if (instance->getPluginDescription().vst3ClassUid == classUid)
            return plugin;
    return {};
}

#include "slot_bridge.inc"

struct ProjectEdit
{
    std::vector<std::shared_ptr<slot_bridge::Link>> isolated;

    std::shared_ptr<slot_bridge::Link> isolatedSlot(unsigned track, unsigned slot) const
    {
        for (auto& link : isolated)
            if (link->track == track && link->slot == slot)
                return link;
        return {};
    }
    const juce::File factory;
    SampleBank prepared;
    std::future<SampleBank> loading;
    ProjectEdit(te::Engine& engine, juce::File factory, bool measureMaster = false) : factory(std::move(factory))
    {
        edit = te::Edit::createSingleTrackEdit(engine);
        edit->tempoSequence.getTempo(0)->setBpm(120.0);
        spare = te::getAudioTracks(*edit)[0];
        auto output = edit->getPluginCache().createNewPlugin(StudioMasterOutput::xmlTypeName, {});
        masterOutput = dynamic_cast<StudioMasterOutput*>(output.get());
        if (!masterOutput)
            throw std::runtime_error("无法创建主输出通道");
        masterOutput->measure = measureMaster;
        master.masterGain = masterOutput->gain;
        edit->getMasterPluginList().insertPlugin(output, 0, nullptr);
        // 主推子与仪表在同一主链末端，Tracktion 自带主推子保持单位增益。
        edit->getMasterVolumePlugin()->setVolumeDb(0.0f);
    }

    tracktion::TimePosition timeAt(double tick) const
    {
        return clock.timeAt(tick);
    }

    double tickAt(double seconds) const
    {
        return clock.tickAt(seconds);
    }

    void replaceTiming(const ProjectClock& next)
    {
        auto& tempo = edit->tempoSequence;
        juce::ValueTree timing(te::IDs::TEMPOSEQUENCE);
        const auto addTempo = [&](tracktion::BeatPosition beat, std::uint32_t micros)
        {
            // 曲线 1 保持当前速度，直到下一点。
            timing.appendChild(te::TempoSetting::create(beat, 60000000.0 / micros, 1.0f), nullptr);
        };
        const auto addMeter = [&](tracktion::BeatPosition beat, std::uint32_t num, std::uint32_t denom)
        {
            juce::ValueTree meter(te::IDs::TIMESIG);
            meter.setProperty(te::IDs::startBeat, beat.inBeats(), nullptr);
            meter.setProperty(te::IDs::numerator, static_cast<int>(num), nullptr);
            meter.setProperty(te::IDs::denominator, static_cast<int>(denom), nullptr);
            timing.appendChild(meter, nullptr);
        };
        auto micros = next.microsPerQuarter, num = next.numerator, denom = next.denominator;
        addTempo({}, micros);
        addMeter({}, num, denom);
        for (const auto& point : next.view())
        {
            const auto beat = next.meterBeatAt(point.tick);
            if (point.microsPerQuarter != micros)
                addTempo(beat, micros = point.microsPerQuarter);
            if (point.numerator != num || point.denominator != denom)
            {
                num = point.numerator;
                denom = point.denominator;
                addMeter(beat, num, denom);
            }
        }
        auto state = tempo.getState();
        state.copyPropertiesAndChildrenFrom(timing, nullptr);
        tempo.updateTempoData();
    }

    void replaceMidi(RuntimeTrack& runtime, const TrackView& value, te::BarStrideMidiTable* cache = nullptr)
    {
        std::unordered_set<std::uint32_t> clipIds;
        for (size_t j = 0; j < value.clipCount; ++j)
        {
            const auto& clipValue = value.clips[j];
            clipIds.insert(clipValue.id);
            const auto finish = clipValue.start + clipValue.length;
            endTick = std::max(endTick, finish);
            const tracktion::TimeRange range(timeAt(clipValue.start), timeAt(finish));
            auto& target = runtime.clips[clipValue.id];
            if (!target.clip)
                target.clip = runtime.track->insertMIDIClip(range, nullptr);
            if (!target.clip)
                throw std::runtime_error("无法创建 MIDI 片段");
            if (!cache || target.clip->getPosition().time != range
                || target.clip->getMidiChannel().getChannelNumber() != runtime.outputChannel()
                || target.noteTiming != timingGeneration
                || !std::ranges::equal(target.lastNotes, std::span(clipValue.notes, clipValue.noteCount))
                || !std::ranges::equal(target.controls, std::span(clipValue.controls, clipValue.controlCount)))
                target.playback.reset();
            if (cache)
                cache->emplace(target.clip.get(), &target.playback);
            if (target.clip->getPosition().time != range)
                target.clip->setPosition({range, {}});
            if (target.clip->getMidiChannel().getChannelNumber() != runtime.outputChannel())
                target.clip->setMidiChannel(te::MidiChannel(runtime.outputChannel()));
            if (target.clip->isSendingBankChanges())
                target.clip->setSendingBankChanges(false);
            target.replaceNotes(clipValue.notes, clipValue.noteCount, clipValue.start, clock, timingGeneration);
            target.replaceControls({clipValue.controls, clipValue.controlCount}, clipValue.start, clock);
        }
        if (auto* instrument=dynamic_cast<te::FourOscPlugin*>(runtime.instrument.plugin.get()))
        {
            const auto mpe=value.clipCount && value.clips[0].controlCount
                && (value.clips[0].controls[0].controller&0x10000u)!=0;
            if (static_cast<bool>(instrument->state[te::IDs::mpe])!=mpe)
                instrument->state.setProperty(te::IDs::mpe,mpe,nullptr);
        }
        for (auto it = runtime.clips.begin(); it != runtime.clips.end();)
        {
            if (clipIds.contains(it->first))
                ++it;
            else
            {
                it->second.clip->removeFromParent();
                it = runtime.clips.erase(it);
            }
        }
    }

    bool replaceProject(const TrackView* values, size_t count, ProjectClock nextClock, te::BarStrideMidiTable* cache = nullptr)
    {
        const auto clockChanged = !clock.sameTiming(nextClock);
        if (clockChanged)
        {
            ++timingGeneration;
            replaceTiming(nextClock);
        }
        auto& masterPlugins = edit->getMasterPluginList();
        auto pluginsReady = updateEffects(master, masterPlugins, nextClock.effects, nextClock.effectCount, 0);
        pluginsReady &= replaceParameters(master, nextClock.parameters, nextClock.parameterCount);
        if (clockChanged)
            timingPoints.assign(nextClock.view().begin(), nextClock.view().end());
        clock = nextClock;
        clock.bypassMaster();
        clock.points = timingPoints.data();
        pluginsReady &= replaceAutomation(master, nextClock.automation, nextClock.automationCount, clockChanged,
            [](const AutomationView&) { return true; });
        if (std::ranges::none_of(master.automation, [](const auto& lane) { return lane.kind == AutomationKind::volume; }))
            masterOutput->setGain(static_cast<float>(nextClock.masterDb));
        std::unordered_set<std::uint32_t> present;
        std::unordered_map<std::uint32_t, int> auxBuses;
        for (size_t i = 0; i < count; ++i)
            if (values[i].bus != 0)
                auxBuses.emplace(values[i].id, static_cast<int>(auxBuses.size()));
        endTick = 0;
        for (size_t i = 0; i < count; ++i)
        {
            const auto& value = values[i];
            present.insert(value.id);
            auto& runtime = tracks[value.id];
            if (!runtime.track)
            {
                if (spare)
                    runtime.track = std::exchange(spare, {});
                else
                    runtime.track = edit->insertNewAudioTrack(te::TrackInsertPoint::getEndOfTracks(*edit), nullptr);
                if (!runtime.track)
                    throw std::runtime_error("无法创建音轨");
                runtime.fader = runtime.track->getVolumePlugin();
                if (auto* meter = runtime.track->getLevelMeterPlugin())
                    runtime.level.connect(&meter->measurer);
            }
            if (runtime.midiChannel != static_cast<int>(value.midiChannel))
            {
                runtime.stopPreview();
                runtime.midiChannel = static_cast<int>(value.midiChannel);
            }
            if (value.bus == 0 && value.audio == 0)
                pluginsReady &= updatePlugin(runtime, runtime.track->pluginList, runtime.instrument, 0, juce::String(value.instrument),
                                             juce::String(value.instrumentState), value.builtinInstrument, BuiltinEffect::none, 0, juce::String(value.instrumentUid));
            else if (value.bus != 0)
                pluginsReady &= updateReturn(runtime, auxBuses.at(value.id));
            else if (runtime.instrument.plugin)
            {
                runtime.stopPreview();
                runtime.instrument.window.reset();
                runtime.instrument.plugin->deleteFromParent();
                runtime.instrument = {};
                runtime.resetParameterTracking(0);
                std::erase_if(runtime.automation, [](const auto& lane) { return lane.kind == AutomationKind::plugin && lane.slot == 0; });
            }
            int effectPosition = (runtime.instrument.plugin || runtime.auxReturn) ? 1 : 0;
            const std::span<const AutomationView> lanes(value.automation, value.automationCount);
            pluginsReady &= updateMacros(runtime, {value.parameters, value.parameterCount}, lanes, effectPosition);
            const bool automateMute = std::ranges::any_of(lanes, [](const auto& lane) { return lane.kind == AutomationKind::mute; });
            if (automateMute && !runtime.muteGate)
            {
                auto gate = edit->getPluginCache().createNewPlugin(te::VolumeAndPanPlugin::xmlTypeName, {});
                runtime.muteGate = dynamic_cast<te::VolumeAndPanPlugin*>(gate.get());
                if (!runtime.muteGate)
                    return false;
                runtime.muteGate->panLaw = te::PanLawLinear;
                runtime.muteGate->smoothingRampTimeSeconds = 0.002;
                runtime.track->pluginList.insertPlugin(gate, effectPosition, nullptr);
            }
            if (!automateMute && runtime.muteGate)
                std::exchange(runtime.muteGate, {})->deleteFromParent();
            if (runtime.muteGate)
                ++effectPosition;
            const std::span<const SendView> sends(value.sends, value.sendCount);
            pluginsReady &= updateSends(runtime, value.sends, value.sendCount, auxBuses);
            auto& plugins = runtime.track->pluginList;
            const auto position = [&](te::Plugin* plugin) {
                if (plugins.indexOf(plugin) != effectPosition)
                {
                    auto parent = plugin->state.getParent();
                    parent.moveChild(parent.indexOf(plugin->state), parent.indexOf(plugins[effectPosition]->state), nullptr);
                }
                ++effectPosition;
            };
            const auto positionSends = [&](SendTap tap) {
                for (const auto& send : sends)
                    if (send.tap == tap)
                        if (auto entry = runtime.sends.find(send.bus); entry != runtime.sends.end())
                            position(entry->second.get());
            };
            positionSends(SendTap::preFx);
            pluginsReady &= updateEffects(runtime, plugins, value.effects, value.effectCount, effectPosition);
            for (auto& [_, slot] : runtime.effects)
                if (slot.plugin)
                    ++effectPosition;
            positionSends(SendTap::preFader);
            if (runtime.cueSend) position(runtime.cueSend.get());
            position(runtime.fader);
            positionSends(SendTap::postFader);
            // Tracktion 在整条插件链末尾取侧链，在此之后才执行 TrackMute。
            const bool mainAudible = value.outputEnabled != 0, keyAudible = value.triggerEnabled != 0;
            const bool sendAudible = std::ranges::any_of(sends, [](const auto& send) { return send.enabled != 0; });
            pluginsReady &= updateOutputGate(runtime, !mainAudible && !keyAudible);
            runtime.instrument.unavailable.clear();
            for (auto& [_, slot] : runtime.effects)
                slot.unavailable.clear();
            pluginsReady &= replaceParameters(runtime, value.parameters, value.parameterCount);
            pluginsReady &= replaceAutomation(runtime, value.automation, value.automationCount, clockChanged,
                [&](const AutomationView& lane) {
                    return lane.kind != AutomationKind::send || std::ranges::any_of(sends,
                        [&](const auto& send) { return send.bus == lane.slot && send.enabled != 0; });
                });
            const auto hasAutomation = [&](AutomationKind kind, std::uint32_t slot = 0) {
                return std::ranges::any_of(runtime.automation, [&](const auto& lane) { return lane.kind == kind && lane.slot == slot; });
            };
            const auto db = static_cast<float>(value.gain);
            if (!hasAutomation(AutomationKind::volume) && std::abs(runtime.fader->getVolumeDb() - db) > 0.001f)
                runtime.fader->setVolumeDb(db);
            const auto pan = static_cast<float>(value.pan) / 100.0f;
            if (!hasAutomation(AutomationKind::pan) && std::abs(runtime.fader->getPan() - pan) > 0.001f)
                runtime.fader->setPan(pan);
            for (size_t j = 0; j < value.sendCount; ++j)
            {
                const auto& send = value.sends[j];
                const auto plugin = runtime.sends.find(send.bus);
                if (plugin == runtime.sends.end() || hasAutomation(AutomationKind::send, send.bus))
                    continue;
                auto& aux = static_cast<te::AuxSendPlugin&>(*plugin->second);
                const auto gain = send.enabled != 0 ? static_cast<float>(send.db) : -100.0f;
                if (std::abs(aux.getGainDb() - gain) > 0.001f)
                    aux.setGainDb(gain);
            }
            const bool sourceMuted = !mainAudible && (keyAudible || !sendAudible);
            if (runtime.track->isMuted(false) != sourceMuted)
                runtime.track->setMute(sourceMuted);

            replaceMidi(runtime, value, cache);
            std::unordered_set<std::uint32_t> audioIds;
            for (size_t j = 0; j < value.audioClipCount; ++j)
            {
                const auto& clip = value.audioClips[j];
                const juce::File file(juce::String(clip.path));
                if (!file.existsAsFile())
                {
                    pluginsReady = false;
                    continue;
                }
                const auto start = timeAt(clip.startTick);
                const auto duration = tracktion::TimeDuration::fromSeconds(double(clip.frames) / clip.sampleRate);
                const auto offset = tracktion::TimeDuration::fromSeconds(double(clip.offset) / clip.sampleRate);
                const te::ClipPosition position{{start, start + duration}, offset};
                auto& target = runtime.audioClips[clip.id];
                if (target && target->getOriginalFile() != file)
                {
                    target->removeFromParent();
                    target = nullptr;
                }
                if (!target)
                {
                    // 同一路径重新生成后，清除文件缺失触发的读取退避。
                    edit->engine.getAudioFileManager().validateFile(te::AudioFile(edit->engine, file), false);
                    target = runtime.track->insertWaveClip(file.getFileNameWithoutExtension(), file, position, false);
                    if (target && clip.frozen != 0)
                    {
                        target->setUsesProxy(false);
                        target->setResamplingQuality(te::ResamplingQuality::lagrange);
                    }
                }
                if (!target)
                {
                    pluginsReady = false;
                    runtime.audioClips.erase(clip.id);
                    continue;
                }
                if (target->getPosition().time != position.time || target->getPosition().getOffset() != offset)
                    target->setPosition(position);
                const auto gain = static_cast<float>(clip.gainCentidb) * 0.01f;
                if (target->getGainDB() != gain)
                    target->setGainDB(gain);
                const auto fadeIn = tracktion::TimeDuration::fromSeconds(clip.fadeInNs / 1.0e9);
                const auto fadeOut = tracktion::TimeDuration::fromSeconds(clip.fadeOutNs / 1.0e9);
                if (target->getFadeIn() != fadeIn || target->getFadeOut() != fadeOut)
                {
                    // 先缩短过长的一端，避免 Tracktion 按旧值缩放新设置。
                    if (target->getFadeOut() > fadeOut)
                        target->setFadeOut(fadeOut);
                    target->setFadeIn(fadeIn);
                    target->setFadeOut(fadeOut);
                }
                audioIds.insert(clip.id);
                endTick = std::max(endTick, clip.end);
            }
            std::erase_if(runtime.audioClips, [&](const auto& entry)
            {
                if (audioIds.contains(entry.first))
                    return false;
                entry.second->removeFromParent();
                return true;
            });
        }
        for (auto it = tracks.begin(); it != tracks.end();)
        {
            if (present.contains(it->first))
                ++it;
            else
            {
                it->second.stopPreview();
                it->second.instrument.window.reset();
                for (auto& [id, effect] : it->second.effects)
                    effect.window.reset();
                edit->deleteTrack(it->second.track.get());
                it = tracks.erase(it);
            }
        }

        // 先断开已经变化的出口，否则反转 Bus 上下游的瞬间会形成反馈。
        for (size_t i = 0; i < count; ++i)
        {
            const auto& value = values[i];
            auto& output = tracks.at(value.id).track->getOutput();
            if (auto* previous = output.getDestinationTrack();
                previous && (!value.outputBus || previous != tracks.at(value.outputBus).track.get()))
                output.setOutputToDefaultDevice(false);
        }
        pluginsReady &= updateSidechains(master, nextClock.effects, nextClock.effectCount);
        // 所有轨道就绪后再按工程 ID 连接，避免依赖创建顺序。
        for (size_t i = 0; i < count; ++i)
        {
            const auto& value = values[i];
            auto& output = tracks.at(value.id).track->getOutput();
            pluginsReady &= updateSidechains(tracks.at(value.id), value.effects, value.effectCount);
            if (value.outputBus != 0)
            {
                auto* bus = tracks.at(value.outputBus).track.get();
                if (output.getDestinationTrack() != bus)
                    output.setOutputToTrack(bus);
                pluginsReady &= output.getDestinationTrack() == bus;
            }
            else if (!output.outputsToDevice(te::DeviceManager::getDefaultAudioOutDeviceName(false), true))
            {
                output.setOutputToDefaultDevice(false);
            }
        }
        edit->dispatchPendingUpdatesSynchronously();
        return pluginsReady;
    }

    bool updateSidechains(RuntimeTrack& runtime, const EffectView* effects, size_t count)
    {
        for (const auto& effect : std::span<const EffectView>(effects, count))
        {
            auto& slot = runtime.effects.at(effect.id);
            if (!slot.plugin)
                continue;
            auto& plugin = *slot.plugin;
            const auto source = effect.source ? tracks.at(effect.source).track->itemID : te::EditItemID{};
            if (plugin.getSidechainSourceID() == source && slot.triggerPort == effect.port)
                continue;
            auto* compressor = dynamic_cast<te::CompressorPlugin*>(&plugin);
            int first = 2, width = 1;
            if (effect.source && !compressor)
            {
                auto* instance = slot.instance();
                const auto port = static_cast<int>(effect.port);
                auto* bus = instance && port < instance->getBusCount(true) ? instance->getBus(true, port) : nullptr;
                if (!bus || !port || instance->getMainBusNumInputChannels() != 2)
                    return false;
                if (!bus->isEnabled() && !static_cast<te::ExternalPlugin&>(plugin).setBusLayout(bus->getLastEnabledLayout(), true, port))
                    return false;
                first = instance->getChannelIndexInProcessBlockBuffer(true, port, 0);
                width = bus->getNumberOfChannels();
                if (first < 2 || width < 1 || width > 2)
                    return false;
            }
            if (compressor)
                compressor->useSidechainTrigger = effect.source != 0;
            while (auto* wire = plugin.getNumWires() ? plugin.getWire(0) : nullptr)
                plugin.breakConnection(wire->sourceChannelIndex, wire->destChannelIndex);
            if (effect.source)
            {
                plugin.makeConnection(0, 0, nullptr);
                plugin.makeConnection(1, 1, nullptr);
                plugin.makeConnection(2, first, nullptr);
                plugin.makeConnection(3, first + width - 1, nullptr);
            }
            slot.triggerPort = effect.port;
            plugin.setSidechainSourceID(source);
            edit->restartPlayback();
        }
        return true;
    }

    bool updateReturn(RuntimeTrack& runtime, int bus)
    {
        if (!runtime.auxReturn)
        {
            auto plugin = edit->getPluginCache().createNewPlugin(te::AuxReturnPlugin::xmlTypeName, {});
            auto* receive = dynamic_cast<te::AuxReturnPlugin*>(plugin.get());
            if (!receive)
                return false;
            receive->busNumber = bus;
            runtime.track->pluginList.insertPlugin(plugin, 0, nullptr);
            if (runtime.track->pluginList.indexOf(plugin.get()) < 0)
                return false;
            runtime.auxReturn = std::move(plugin);
        }
        else if (auto& receive = static_cast<te::AuxReturnPlugin&>(*runtime.auxReturn); receive.busNumber != bus)
        {
            receive.busNumber = bus;
            edit->restartPlayback();
        }
        return true;
    }

    bool updateSends(RuntimeTrack& runtime, const SendView* sends, size_t count,
                     const std::unordered_map<std::uint32_t, int>& auxBuses)
    {
        for (auto it = runtime.sends.begin(); it != runtime.sends.end();)
        {
            if (std::any_of(sends, sends + count, [id = it->first](const auto& send) { return send.bus == id; }))
                ++it;
            else
            {
                it->second->deleteFromParent();
                it = runtime.sends.erase(it);
            }
        }
        for (size_t i = 0; i < count; ++i)
        {
            const auto& send = sends[i];
            const auto number = auxBuses.at(send.bus);
            auto found = runtime.sends.find(send.bus);
            if (found == runtime.sends.end())
            {
                auto plugin = edit->getPluginCache().createNewPlugin(te::AuxSendPlugin::xmlTypeName, {});
                auto* aux = dynamic_cast<te::AuxSendPlugin*>(plugin.get());
                if (!aux)
                    return false;
                aux->busNumber = number;
                aux->setGainDb(static_cast<float>(send.db));
                auto& plugins = runtime.track->pluginList;
                const auto index = runtime.outputGate ? plugins.indexOf(runtime.outputGate.get()) : -1;
                plugins.insertPlugin(plugin, index, nullptr);
                if (runtime.track->pluginList.indexOf(plugin.get()) < 0)
                    return false;
                runtime.sends.emplace(send.bus, std::move(plugin));
                continue;
            }
            auto& aux = static_cast<te::AuxSendPlugin&>(*found->second);
            if (aux.busNumber != number)
            {
                aux.busNumber = number;
                edit->restartPlayback();
            }
        }
        return true;
    }

    bool updateOutputGate(RuntimeTrack& runtime, bool blocked)
    {
        if (!blocked)
        {
            if (runtime.outputGate)
                std::exchange(runtime.outputGate, {})->deleteFromParent();
            return true;
        }
        if (!runtime.outputGate)
        {
            auto plugin = edit->getPluginCache().createNewPlugin(te::VolumeAndPanPlugin::xmlTypeName, {});
            auto* gate = dynamic_cast<te::VolumeAndPanPlugin*>(plugin.get());
            if (!gate)
                return false;
            gate->panLaw = te::PanLawLinear;
            gate->setVolumeDb(-100.0f);
            runtime.track->pluginList.insertPlugin(plugin, -1, nullptr);
            if (runtime.track->pluginList.indexOf(plugin.get()) < 0)
                return false;
            runtime.outputGate = std::move(plugin);
        }
        return true;
    }

    bool updateMacros(RuntimeTrack& runtime, std::span<const ParameterView> parameters,
                      std::span<const AutomationView> lanes, int& position)
    {
        std::array<bool, 6> automated{};
        for (const auto& lane : lanes)
            if (lane.kind == AutomationKind::macro && lane.parameter < automated.size())
                automated[lane.parameter] = true;
        std::array<std::uint32_t, 6> values{50, 50, 0, 0, 50, 50};
        for (const auto& parameter : parameters)
            if (parameter.slot == macroSlot && parameter.index < values.size())
                values[parameter.index] = parameter.value;
        const bool changed = values != runtime.macros || automated != runtime.automatedMacros;
        const auto& instrument = runtime.instrument;
        const bool synth = instrument.synthDefaults.has_value();
        if (synth)
        {
            auto& oscillator = static_cast<te::FourOscPlugin&>(*instrument.plugin);
            const auto& defaults = *instrument.synthDefaults;
            const auto shift = static_cast<float>(values[0]) - 50.0f;
            const auto cutoff = instrument.builtinInstrument == BuiltinInstrument::subBass
                ? std::lerp(38.0f, defaults.cutoff, values[0] / 50.0f)
                : defaults.cutoff + shift * 0.66f;
            const auto set = [](const auto& param, float value) {
                value = std::clamp(value, param->valueRange.start, param->valueRange.end);
                if (param->getCurrentExplicitValue() != value)
                    param->setParameter(value, juce::sendNotificationSync);
            };
            const auto filter = values[0] == 50 && !automated[0] ? defaults.filterType : 1;
            if (oscillator.filterTypeValue.get() != filter)
                oscillator.filterTypeValue = filter;
            set(oscillator.filterFreq, cutoff);
            const auto envelopeScale = [](std::uint32_t value) { return std::exp2((static_cast<float>(value) - 50.0f) / 12.5f); };
            set(oscillator.ampAttack, defaults.attack * envelopeScale(values[4]));
            set(oscillator.ampRelease, defaults.release * envelopeScale(values[5]));
        }
        const auto setup = [&](auto& slot, const char* type, bool enabled, auto apply)
        {
            if (!slot && enabled)
            {
                slot = edit->getPluginCache().createNewPlugin(type, {});
                if (!slot)
                    return false;
                runtime.track->pluginList.insertPlugin(slot, position, nullptr);
                if (runtime.track->pluginList.indexOf(slot.get()) < 0)
                {
                    slot.reset();
                    return false;
                }
            }
            if (slot)
            {
                auto& plugins = runtime.track->pluginList;
                if (plugins.indexOf(slot.get()) != position)
                {
                    auto parent = slot->state.getParent();
                    parent.moveChild(parent.indexOf(slot->state), parent.indexOf(plugins[position]->state), nullptr);
                }
                ++position;
                if (changed)
                {
                    if (enabled)
                        apply(slot.get());
                    if (slot->isEnabled() != enabled)
                        slot->setEnabled(enabled);
                }
            }
            return true;
        };
        const auto ready = setup(runtime.macroEq, te::EqualiserPlugin::xmlTypeName, (!synth && (values[0] != 50 || automated[0])) || values[1] != 50 || automated[1],
            [&](te::Plugin* plugin) {
                auto& eq = static_cast<te::EqualiserPlugin&>(*plugin);
                eq.setHighFreq(3200.0f);
                eq.setHighGain(synth ? 0.0f : (static_cast<float>(values[0]) - 50.0f) * 0.24f);
                eq.setLowFreq(240.0f);
                eq.setLowGain((static_cast<float>(values[1]) - 50.0f) * 0.18f);
            }) && setup(runtime.macroCompressor, te::CompressorPlugin::xmlTypeName, values[2] != 0 || automated[2],
            [&](te::Plugin* plugin) {
                auto& compressor = static_cast<te::CompressorPlugin&>(*plugin);
                const auto amount = static_cast<float>(values[2]) / 100.0f;
                compressor.setThreshold(juce::Decibels::decibelsToGain(-12.0f - 27.0f * amount));
                compressor.setRatio(1.0f + 5.0f * amount);
            }) && setup(runtime.macroReverb, te::ReverbPlugin::xmlTypeName, values[3] != 0 || automated[3],
            [&](te::Plugin* plugin) {
                auto& reverb = static_cast<te::ReverbPlugin&>(*plugin);
                const auto wet = static_cast<float>(values[3]) * 0.005f;
                reverb.setRoomSize(0.4f + wet);
                reverb.setWet(wet);
                reverb.setDry(1.0f - wet * 0.4f);
            });
        if (ready)
        {
            runtime.automatedMacros = automated;
            runtime.macros = values;
        }
        return ready;
    }

    bool updateEffects(RuntimeTrack& runtime, te::PluginList& plugins, const EffectView* effects, size_t count, int position)
    {
        std::unordered_set<std::uint32_t> ids;
        for (size_t i = 0; i < count; ++i)
            ids.insert(effects[i].id);
        for (auto it = runtime.effects.begin(); it != runtime.effects.end();)
        {
            if (ids.contains(it->first))
            {
                ++it;
                continue;
            }
            const auto id = it->first;
            it->second.window.reset();
            if (it->second.plugin)
                it->second.plugin->deleteFromParent();
            runtime.resetParameterTracking(id);
            std::erase_if(runtime.automation, [id](const auto& lane) { return (lane.kind == AutomationKind::plugin || lane.kind == AutomationKind::bypass) && lane.slot == id; });
            it = runtime.effects.erase(it);
        }
        bool ready = true;
        for (size_t i = 0; i < count; ++i)
        {
            const auto& effect = effects[i];
            auto& slot = runtime.effects[effect.id];
            ready &= updatePlugin(runtime, plugins, slot, effect.id, juce::String(effect.path), juce::String(effect.state),
                                  BuiltinInstrument::synth, effect.builtin, position, juce::String(effect.classUid));
            if (!slot.plugin)
                continue;
            if (plugins.indexOf(slot.plugin.get()) != position)
            {
                auto parent = slot.plugin->state.getParent();
                auto* sibling = plugins[position];
                parent.moveChild(parent.indexOf(slot.plugin->state), parent.indexOf(sibling->state), nullptr);
            }
            ++position;
        }
        return ready;
    }

    bool updatePlugin(RuntimeTrack& runtime, te::PluginList& plugins, PluginSlot& slot, std::uint32_t id,
                      const juce::String& path, const juce::String& state,
                      BuiltinInstrument builtin, BuiltinEffect effect, int position, const juce::String& classUid)
    {
        // 补齐工厂采样后，下次同步必须重新加载原音色。
        const auto restored = slot.fallback && factorySfz(builtin).file
            && factory.getChildFile(factorySfz(builtin).file).existsAsFile();
        const auto remote = std::ranges::find_if(isolated, [&](const auto& link) {
            return path.endsWithIgnoreCase(".vst3") && id == link->slot && (link->track == 0 ? &runtime == &master
                : tracks.contains(link->track) && &runtime == &tracks.at(link->track));
        });
        const auto* proxy = dynamic_cast<slot_bridge::Insert*>(slot.plugin.get());
        const auto samePlugin = slot.plugin && !restored && slot.path == path && slot.classUid == classUid
            && (remote == isolated.end() ? !proxy : proxy && proxy->link == *remote)
            && (path.isNotEmpty() || (slot.builtinInstrument == builtin && slot.builtinEffect == effect));
        if (samePlugin)
        {
            if (slot.state == state)
                return true;
            if (!restorePluginState(slot, state))
                return false;
            runtime.resetParameterTracking(id);
            return true;
        }

        const auto instrument = id == 0;
        std::optional<BuiltinInstrument> fallback;
        auto plugin = remote != isolated.end() ? edit->getPluginCache().createNewPlugin(slot_bridge::Insert::xmlTypeName,{})
                             : createPlugin(*edit, factory, path, instrument, builtin, effect, fallback, classUid, &prepared);
        if (remote != isolated.end())
        {
            auto* proxy = dynamic_cast<slot_bridge::Insert*>(plugin.get());
            if (!proxy || !state.isEmpty() || classUid.isEmpty() || !path.endsWithIgnoreCase(".vst3")) return false;
            if (!proxy->attach(*remote)) return false;
        }
        if (!plugin && !path.endsWithIgnoreCase(".vst3"))
            return false;
        PluginSlot replacement{plugin, path, builtin, effect, classUid};
        replacement.fallback = fallback;
        if (auto* oscillator = dynamic_cast<te::FourOscPlugin*>(plugin.get()))
            replacement.synthDefaults = PluginSlot::SynthDefaults{oscillator->filterFreq->getCurrentExplicitValue(),
                oscillator->ampAttack->getCurrentExplicitValue(), oscillator->ampRelease->getCurrentExplicitValue(),
                oscillator->filterTypeValue.get()};
        if (auto* instance = replacement.instance())
            instance->getStateInformation(replacement.initialState);
        if (plugin && !restorePluginState(replacement, state))
            return false;
        if (instrument)
            runtime.stopPreview();
        slot.window.reset();
        if (slot.plugin)
            slot.plugin->deleteFromParent();
        if (plugin)
        {
            plugins.insertPlugin(plugin, position, nullptr);
            if (plugins.indexOf(plugin.get()) < 0)
                return false;
        }
        slot = std::move(replacement);
        if (instrument)
            runtime.macros.fill(std::numeric_limits<std::uint32_t>::max());
        runtime.resetParameterTracking(id);
        std::erase_if(runtime.automation, [id](const auto& lane) { return (lane.kind == AutomationKind::plugin || lane.kind == AutomationKind::bypass) && lane.slot == id; });
        return true;
    }

    static bool replaceParameters(RuntimeTrack& runtime, const ParameterView* values, size_t count)
    {
        if (count == 0 && runtime.parameters.empty())
            return true;
        std::unordered_set<std::uint64_t> present;
        auto ready = true;
        for (size_t i = 0; i < count; ++i)
        {
            const auto& value = values[i];
            if (value.slot == macroSlot)
                continue;
            const auto key = (static_cast<std::uint64_t>(value.slot) << 32) | value.index;
            auto parameter = runtime.parameter(value.slot, value.index);
            if (!parameter)
            {
                auto* slot = runtime.pluginSlot(value.slot);
                if (slot && slot->path.endsWithIgnoreCase(".vst3"))
                    slot->unavailable.insert(value.index);
                else
                    ready = false;
                continue;
            }
            present.insert(key);
            const auto [entry, created] = runtime.parameters.try_emplace(
                key, RuntimeTrack::AppliedParameter{value.value, parameter.getValue()});
            if (created || entry->second.value != value.value)
            {
                parameter.setValue(value.value / parameterScale);
                entry->second.value = value.value;
            }
        }
        for (auto it = runtime.parameters.begin(); it != runtime.parameters.end();)
        {
            if (present.contains(it->first))
            {
                ++it;
                continue;
            }
            if (auto parameter = runtime.parameter(static_cast<std::uint32_t>(it->first >> 32), static_cast<std::uint32_t>(it->first)))
                parameter.setValue(it->second.baseline);
            it = runtime.parameters.erase(it);
        }
        return ready;
    }

    static te::AutomatableParameter* automationParameter(RuntimeTrack& runtime, const AutomationLane& lane)
    {
        switch (lane.kind)
        {
            case AutomationKind::volume: return runtime.masterGain ? runtime.masterGain.get() : runtime.fader->volParam.get();
            case AutomationKind::mute: return runtime.muteGate ? runtime.muteGate->volParam.get() : nullptr;
            case AutomationKind::macro:
            {
                auto* synth = dynamic_cast<te::FourOscPlugin*>(runtime.instrument.plugin.get());
                const auto get = [](te::Plugin* p, const char* id) { return p ? p->getAutomatableParameterByID(id).get() : nullptr; };
                switch (lane.parameter)
                {
                    case 0: return synth ? synth->filterFreq.get() : get(runtime.macroEq.get(), "High-pass gain");
                    case 1: return get(runtime.macroEq.get(), "Low-pass gain");
                    case 2: return get(runtime.macroCompressor.get(), "threshold");
                    case 3: return get(runtime.macroReverb.get(), "wet level");
                    case 4: return synth ? synth->ampAttack.get() : nullptr;
                    case 5: return synth ? synth->ampRelease.get() : nullptr;
                    default: return nullptr;
                }
            }
            case AutomationKind::bypass:
            {
                auto* slot = runtime.pluginSlot(lane.slot);
                if (!slot || !slot->plugin)
                    return nullptr;
                if (auto* external = dynamic_cast<te::ExternalPlugin*>(slot->plugin.get()))
                    return lane.parameter == 0 ? external->dryGain.get() : external->wetGain.get();
                return slot->plugin->getAutomatableParameterByID("barstride_bypass").get();
            }
            case AutomationKind::pan: return runtime.fader->panParam.get();
            case AutomationKind::send:
            {
                const auto send = runtime.sends.find(lane.slot);
                return send == runtime.sends.end() ? nullptr : static_cast<te::AuxSendPlugin&>(*send->second).gain.get();
            }
            case AutomationKind::plugin: break;
        }
        auto* slot = runtime.pluginSlot(lane.slot);
        if (!slot)
            return nullptr;
        if (slot->instance())
        {
            auto* target = slot->externalParameter(lane.parameter);
            if (!target || !target->isAutomatable())
                return nullptr;
            for (auto* parameter : slot->plugin->getAutomatableParameters())
            {
                auto* external = dynamic_cast<te::ExternalAutomatableParameter*>(parameter);
                if (external && external->getParameterIndex() == target->getParameterIndex())
                    return external;
            }
        }
        if (auto* proxy = dynamic_cast<slot_bridge::Insert*>(slot->plugin.get()))
            return proxy->getAutomatableParameterByID("vst3_" + juce::String(lane.parameter)).get();
        return slot->nativeParameter(lane.parameter).get();
    }

    bool replaceAutomation(RuntimeTrack& runtime, const AutomationView* values, size_t count, bool clockChanged, const auto& enabled)
    {
        if (count == 0 && runtime.automation.empty())
            return true;
        std::vector<AutomationLane> next;
        next.reserve(count);
        for (size_t i = 0; i < count; ++i)
        {
            const auto& lane = values[i];
            if (lane.count == 0 || !enabled(lane))
                continue;
            next.push_back({lane.kind, lane.slot, lane.parameter, {lane.points, lane.points + lane.count}});
            if (lane.kind == AutomationKind::bypass)
                if (auto* slot = runtime.pluginSlot(lane.slot); slot && slot->instance())
                    next.push_back({lane.kind, lane.slot, 1, {lane.points, lane.points + lane.count}});
        }
        if (!clockChanged && runtime.automation == next)
            return true;

        std::unordered_set<te::AutomatableParameter*> changed;
        for (const auto& old : runtime.automation)
            if (auto* parameter = automationParameter(runtime, old))
            {
                parameter->getCurve().clear();
                if (old.kind == AutomationKind::bypass)
                    parameter->setParameter(static_cast<float>(old.parameter), juce::dontSendNotification);
                changed.insert(parameter);
            }
        runtime.automation.clear();
        auto ready = true;
        for (auto& lane : next)
        {
            auto* parameter = automationParameter(runtime, lane);
            if (!parameter)
            {
                auto* slot = (lane.kind == AutomationKind::plugin || lane.kind == AutomationKind::bypass) ? runtime.pluginSlot(lane.slot) : nullptr;
                if (!slot || !slot->path.endsWithIgnoreCase(".vst3"))
                    ready = false;
                else if (lane.kind == AutomationKind::plugin)
                    slot->unavailable.insert(lane.parameter);
                continue;
            }
            auto& curve = parameter->getCurve();
            for (const auto& point : lane.points)
            {
                const auto ratio = point.value / parameterScale;
                auto value = lane.kind == AutomationKind::volume || lane.kind == AutomationKind::send
                    ? std::lerp(te::decibelsToVolumeFaderPosition(-60.0f), te::decibelsToVolumeFaderPosition(6.0f), ratio)
                    : parameter->valueRange.convertFrom0to1(ratio);
                if (lane.kind == AutomationKind::mute)
                    value = ratio >= 0.5f ? 0.0f : te::decibelsToVolumeFaderPosition(0.0f);
                if (lane.kind == AutomationKind::bypass)
                    value = ((ratio >= 0.5f) != (lane.parameter != 0)) ? 1.0f : 0.0f;
                if (lane.kind == AutomationKind::macro)
                {
                    const auto& defaults = runtime.instrument.synthDefaults;
                    const auto shift = ratio * 100.0f - 50.0f;
                    switch (lane.parameter)
                    {
                        case 0: value = !defaults ? shift * 0.24f : runtime.instrument.builtinInstrument == BuiltinInstrument::subBass
                            ? std::lerp(38.0f, defaults->cutoff, ratio * 2.0f) : defaults->cutoff + shift * 0.66f; break;
                        case 1: value = shift * 0.18f; break;
                        case 2: value = juce::Decibels::decibelsToGain(-12.0f - 27.0f * ratio); break;
                        case 3: value = ratio * 0.5f; break;
                        case 4: case 5: value = (lane.parameter == 4 ? defaults->attack : defaults->release) * std::exp2(shift / 12.5f); break;
                    }
                    value = std::clamp(value, parameter->valueRange.start, parameter->valueRange.end);
                }
                // Tracktion 的 1 表示保持前值，±0.5 覆盖完整的二次贝塞尔控制范围。
                const auto step = point.curve == 1 || lane.kind == AutomationKind::mute || lane.kind == AutomationKind::bypass;
                curve.addPoint(timeAt(point.tick), value, step ? 1.0f : point.curve == 2 ? point.bend * 0.005f : 0.0f);
            }
            changed.insert(parameter);
            runtime.automation.push_back(std::move(lane));
        }
        // 可以立即开始快速离线导出，不能等待 Tracktion 延后构建曲线。
        for (auto* parameter : changed)
            parameter->updateStream();
        return ready;
    }

    std::unique_ptr<te::Edit> edit;
    te::AudioTrack::Ptr spare;
    std::unordered_map<std::uint32_t, RuntimeTrack> tracks;
    RuntimeTrack master;
    StudioMasterOutput* masterOutput = nullptr;
    std::uint32_t endTick = 0;
    std::vector<TimingPoint> timingPoints;
    std::uint64_t timingGeneration{1};
    ProjectClock clock{500000, 4, 4, 0, nullptr, 0};
};

struct RenderOptions
{
    std::uint32_t start, end, sampleRate, bits, includeMaster, dither, tailMs;
};

// 只修改离线副本。选区之后的新音符和音频不能被算作前一段的混响尾音。
void prepareTail(ProjectEdit& project, RenderOptions& options, std::span<const TrackView> tracks)
{
    const auto end = project.timeAt(options.end);
    const auto trim = [end](te::Clip& clip)
    {
        if (clip.getPosition().time.getStart() >= end)
            clip.removeFromParent();
        else if (clip.getPosition().time.getEnd() > end)
            clip.setEnd(end, true);
    };
    const auto chainTail = [](auto& plugins)
    {
        double duration = 0;
        for (auto plugin : plugins)
        {
            auto seconds = std::max(0.0, plugin->getTailLength());
            // 内置混响与延迟没有提供尾音报告，延迟按反馈衰减至 -80 dB 估算。
            if (auto* delay = dynamic_cast<te::DelayPlugin*>(&*plugin))
            {
                const auto decay = -delay->feedbackDb->getCurrentValue();
                seconds = decay > 0 ? delay->lengthMs.get() * .001 * (1 + std::ceil(80.0 / decay)) : 60.0;
            }
            else if (dynamic_cast<te::ReverbPlugin*>(&*plugin) && seconds == 0)
                seconds = 5.0;
            duration += seconds;
        }
        return duration;
    };
    for (auto& [id, track] : project.tracks)
    {
        for (auto& item : track.clips)
            trim(*item.second.clip);
        for (auto& item : track.audioClips)
            trim(*item.second);
    }
    if (options.tailMs != UINT32_MAX)
        return;
    // 对串联总线累加，平行信号取较长一条。所有分轨沿用本次解析结果。
    std::unordered_map<std::uint32_t, std::vector<std::uint32_t>> routes;
    std::unordered_map<std::uint32_t, size_t> degree;
    std::unordered_map<std::uint32_t, double> upstream;
    for (const auto& track : tracks)
    {
        auto& targets = routes[track.id];
        if (track.outputBus)
            targets.push_back(track.outputBus);
        for (const auto& send : std::span<const SendView>(track.sends, track.sendCount))
            targets.push_back(send.bus);
        for (auto target : targets)
            ++degree[target];
    }
    std::vector<std::uint32_t> ready;
    for (const auto& track : tracks)
        if (degree[track.id] == 0)
            ready.push_back(track.id);
    double tail = 0;
    while (!ready.empty())
    {
        const auto id = ready.back();
        ready.pop_back();
        const auto decay = upstream[id] + chainTail(project.tracks.at(id).track->pluginList);
        tail = std::max(tail, decay);
        for (auto target : routes.at(id))
        {
            upstream[target] = std::max(upstream[target], decay);
            if (--degree[target] == 0)
                ready.push_back(target);
        }
    }
    if (options.includeMaster)
        tail += chainTail(project.edit->getMasterPluginList());
    options.tailMs = static_cast<std::uint32_t>(std::ceil(std::min(tail, 60.0) * 1000.0));
}

struct AudioRender
{
    AudioRender(ProjectEdit& project, const juce::File& output, RenderOptions& options, std::span<const TrackView> tracks = {})
        // 渲染只使用一次性工程副本，结束时无需为它重建实时播放图。
        : edit(*project.edit), rendering(edit, false), temporary(output)
    {
        te::Renderer::turnOffAllPlugins(edit);
        te::Renderer::Parameters params(edit);
        params.destFile = temporary.getFile();
        if (output.hasFileExtension("flac"))
        {
            params.audioFormat = &flac;
            params.quality = 5;
        }
        else
            params.audioFormat = &format;
        const auto boundary = [&](std::uint32_t tick)
        {
            const auto frame = std::round(project.timeAt(tick).inSeconds() * options.sampleRate);
            return tracktion::TimePosition::fromSeconds(frame / options.sampleRate);
        };
        params.sampleRateForAudio = options.sampleRate;
        // 部分 VST3 在收到第一块参数事件后才确定延迟。先在离线副本上完成初始化，
        // 再让 Tracktion 缓存并行路径延迟，避免直达声和发送声错位。
        const auto primeSlot = [&](const PluginSlot& slot)
        {
                auto* fx = slot.instance();
                if (!fx || !slot.plugin->isEnabled()) return;
                const int frames = params.blockSizeForAudio;
                fx->setNonRealtime(true);
                fx->prepareToPlay(options.sampleRate, frames);
                juce::AudioBuffer<float> silence(std::max({2, fx->getTotalNumInputChannels(), fx->getTotalNumOutputChannels()}), frames);
                silence.clear();
                juce::MidiBuffer midi;
                fx->processBlock(silence, midi);
                fx->reset();
                latency.emplace_back(fx, fx->getLatencySamples(), fx->getTailLengthSeconds());
        };
        for (const auto& [id, track] : project.tracks)
        {
            primeSlot(track.instrument);
            for (const auto& [slot, effect] : track.effects) primeSlot(effect);
        }
        if (options.includeMaster)
            for (const auto& [slot, effect] : project.master.effects) primeSlot(effect);
        automaticTail = options.tailMs == UINT32_MAX;
        if (options.tailMs != 0) prepareTail(project, options, tracks);
        params.time = {boundary(options.start), boundary(options.end) + tracktion::TimeDuration::fromSeconds(options.tailMs / 1000.0)};
        for (const auto& slot : latency) std::get<0>(slot)->releaseResources();
        // 内置鼓组在 createDrumKit 中同步读完采样，与合成器一样处理全部预卷块，无需逐块休眠。
        params.waitDuringPrecount = !latency.empty() || !std::ranges::all_of(project.tracks, [](const auto& item) {
            const auto& track = item.second;
            return track.audioClips.empty() && (!track.instrument.plugin || track.instrument.synthDefaults.has_value()
                || dynamic_cast<DrumKitPlugin*>(track.instrument.plugin.get()) != nullptr);
        });
        params.ditheringEnabled = options.dither != 0;
        params.bitDepth = static_cast<int>(options.bits);
        params.canRenderInMono = false;
        params.useMasterPlugins = options.includeMaster != 0;
        params.checkNodesForAudio = false;
        task = std::make_unique<te::Renderer::RenderTask>(juce::String{}, params, nullptr, nullptr);

    }

    ~AudioRender()
    {
        task.reset();
        te::Renderer::turnOffAllPlugins(edit);
    }

    std::uint32_t step(float& progress)
    {
        for (int block = 0; block < 16; ++block)
        {
            const auto status = task->runJob();
            // 延迟或报告的尾音增长会使已排定的补偿图、输出范围失效。
            for (const auto& [fx, expected, tail] : latency)
                if (fx->getLatencySamples() != expected || (automaticTail && fx->getTailLengthSeconds() > tail + 0.001))
                    return 0;
            if (status == juce::ThreadPoolJob::jobNeedsRunningAgain)
                continue;
            const auto rendered = task->errorMessage.isEmpty() && temporary.getFile().existsAsFile();
            task.reset();
            return rendered && temporary.overwriteTargetFileWithTemporary() ? 1 : 0;
        }
        progress = task->getCurrentTaskProgress();
        return 2;
    }

    te::Edit& edit;
    bool automaticTail = false;
    std::vector<std::tuple<juce::AudioPluginInstance*, int, double>> latency;
    te::Edit::ScopedRenderStatus rendering;
    juce::TemporaryFile temporary;
    juce::WavAudioFormat format;
    juce::FlacAudioFormat flac;
    std::unique_ptr<te::Renderer::RenderTask> task;
};

struct PendingExport
{
    PendingExport(std::unique_ptr<ProjectEdit> copy, const juce::File& output,
                  RenderOptions& options, std::span<const TrackView> tracks)
        : snapshot(std::move(copy)), render(*snapshot, output, options, tracks) {}

    std::unique_ptr<ProjectEdit> snapshot;
    AudioRender render;
};

struct Recording : te::TransportControl::Listener, te::InputDeviceInstance::Consumer
{
    explicit Recording(te::TransportControl& owner, te::EditItemID target) : transport(owner), track(target)
    {
        transport.addListener(this);
    }

    ~Recording() override { transport.removeListener(this); }

    void recordingFinished(te::InputDeviceInstance&, te::EditItemID target,
                           const juce::ReferenceCountedArray<te::Clip>& clips) override
    {
        if (target != track)
            return;
        for (const auto& recorded : clips)
        {
            if (auto* midi = dynamic_cast<te::MidiClip*>(recorded))
                midiClips.add(midi);
            else if (auto* audio = dynamic_cast<te::WaveAudioClip*>(recorded))
                clip = audio;
        }
    }

    bool recordMPE{};
    void handleIncomingMidiMessage(const juce::MidiMessage& message, te::MPESourceID) override
    {
        if (midiChannel != 0 && message.getChannel() != midiChannel)
            return;
        if (!message.isNoteOnOrOff() && !message.isController() && !message.isPitchWheel() && !message.isProgramChange() && !(recordMPE && message.isChannelPressure()))
            return;
        auto* context = transport.getCurrentPlaybackContext();
        if (!context || !transport.isPlaying())
            return;
        const auto delta = message.getTimeStamp() - context->edit.engine.getDeviceManager().getCurrentStreamTime();
        const auto time = context->getPosition().inSeconds() + std::clamp(delta, -0.02, 0.02);
        if (time < start.inSeconds())
            return;
        const juce::ScopedLock lock(midiMutex);
        midiEvents.emplace_back(message, time);
    }

    bool checkWriters(te::Edit& edit, bool starting)
    {
        auto* device = edit.engine.getDeviceManager().deviceManager.getCurrentAudioDevice();
        if (starting && device)
        {
            inputDevice = device->getName();
            inputMask = device->getActiveInputChannels();
            inputRate = device->getCurrentSampleRate();
            inputBuffer = device->getCurrentBufferSizeSamples();
        }
        else if (!starting && inputRate > 0 && (!device || inputDevice != device->getName()
                 || inputMask != device->getActiveInputChannels() || inputRate != device->getCurrentSampleRate()
                 || inputBuffer != device->getCurrentBufferSizeSamples()))
            return false;
        const auto inputs = edit.getAllInputDevices();
        auto active = [&](Recording& take) {
            for (auto* input : inputs)
                if (input->isRecording(take.track))
                {
                    if (!starting) return true;
                    take.file = input->getRecordingFile(take.track);
                    return take.file.existsAsFile();
                }
            return false;
        };
        if (!active(*this)) return false;
        for (auto& other : others)
            if (!active(*other)) return false;
        return true;
    }

    juce::String inputDevice;
    juce::BigInteger inputMask;
    double inputRate = 0.0;
    int inputBuffer = 0;
    std::vector<std::unique_ptr<Recording>> others;
    std::uint32_t owner = 0, loopEnd = 0, testFrames = 0;
    te::TransportControl& transport;
    te::EditItemID track;
    int midiChannel = 0;
    juce::CriticalSection midiMutex;
    std::vector<juce::MidiMessage> midiEvents;
    te::WaveAudioClip::Ptr clip;
    juce::ReferenceCountedArray<te::MidiClip> midiClips;
    std::shared_ptr<te::MidiInputDevice> midiDevice;
    te::InputDevice::MonitorMode monitor = te::InputDevice::MonitorMode::automatic;
    bool merge = false, replace = false, expression = false;
    juce::String quantisation;
    juce::File file;
    tracktion::TimePosition start;
    bool countIn = false;
};

struct Session
{
    Session(const wchar_t* folder, std::uint32_t hostedThreads, const wchar_t* instruments)
        : engine(std::make_unique<Settings>(juce::File(juce::String(folder))),
                 nullptr, std::make_unique<DeviceBehaviour>(hostedThreads)), hosted(hostedThreads != 0)
    {
        if (hosted)
        {
            auto& device = engine.getDeviceManager().getHostedAudioDeviceInterface();
            // 虚拟设备无需追赶声卡时钟，繁忙时也要把每个输入块送入录音。
            engine.getDeviceManager().setCpuLimitBeforeMuting(1.0);
            te::HostedAudioDeviceInterface::Parameters params;
            params.inputChannels = 4;
            params.outputChannels = testOutputs;
            params.sampleRate = 48000.0;
            params.blockSize = testBlock;
            device.initialise(params);
            device.prepareToPlay(params.sampleRate, params.blockSize);
            engine.getDeviceManager().rescanMidiDeviceList();
            engine.getDeviceManager().dispatchPendingUpdates();
        }
        else
        {
            engine.getDeviceManager().initialise(0, 2);
        }
        engine.getPluginManager().createBuiltInType<DrumKitPlugin>();
        engine.getPluginManager().createBuiltInType<SfzInstrument>();
        engine.getPluginManager().createBuiltInType<Bypassable<te::LowPassPlugin, BuiltinEffect::lowPass>>();
        engine.getPluginManager().createBuiltInType<Bypassable<te::CompressorPlugin, BuiltinEffect::compressor>>();
        engine.getPluginManager().createBuiltInType<Bypassable<te::EqualiserPlugin, BuiltinEffect::equaliser>>();
        engine.getPluginManager().createBuiltInType<Bypassable<te::ReverbPlugin, BuiltinEffect::reverb>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioDelay, BuiltinEffect::delay>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioChorus, BuiltinEffect::chorus>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioSaturation, BuiltinEffect::saturation>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioDynamicEQ, BuiltinEffect::dynamicEq>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioLimiter, BuiltinEffect::limiter>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioEffect<processing::Multiband>, BuiltinEffect::multibandCompressor>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioEffect<processing::DeEsser>, BuiltinEffect::deEsser>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioEffect<processing::Transient>, BuiltinEffect::transientShaper>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioEffect<processing::Convolution>, BuiltinEffect::convolution>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioEffect<processing::Stereo>, BuiltinEffect::stereoImager>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioEffect<processing::Phase>, BuiltinEffect::phaseAlign>>();
        engine.getPluginManager().createBuiltInType<Bypassable<StudioEffect<processing::Mastering>, BuiltinEffect::mastering>>();
        engine.getPluginManager().createBuiltInType<StudioMasterOutput>();
        engine.getPluginManager().createBuiltInType<slot_bridge::Insert>();
        project = std::make_unique<ProjectEdit>(engine, juce::File(juce::String(instruments)), true);
        auto& devices = engine.getDeviceManager();
        if (!devices.findMidiInputDeviceForID(computerMidiDeviceId()))
            (void) devices.createVirtualMidiDevice(computerMidiName);
        devices.rescanMidiDeviceListImmediately();
    }

    void stopInstrumentPreview()
    {
        if (auto* previous = std::exchange(activePreview, nullptr))
        {
            auto& transport = previous->edit->getTransport();
            previewLevel.connect(nullptr);
            transport.stop(false, true);
            transport.setPosition({});
        }
    }

    bool deviceReady()
    {
        auto* device = engine.getDeviceManager().deviceManager.getCurrentAudioDevice();
        return device && device->isOpen();
    }

    void releaseComputerRecordingNotes(Recording* take)
    {
        if (take && take->midiDevice)
            for (const auto pitch : computerRecordingPitches)
                take->midiDevice->handleIncomingMidiMessage(nullptr, juce::MidiMessage::noteOff(std::max(1, take->midiChannel), pitch));
        computerRecordingPitches.clear();
    }

    void clearLiveNotes()
    {
        releaseComputerRecordingNotes(recording.get());
        for (auto& [id, track] : project->tracks)
            track.stopPreview();
        te::midiPanic(*project->edit, false);
    }

    void stopAt(double tick)
    {
        clearLiveNotes();
        project->edit->getTransport().stop(false, false);
        project->edit->getTransport().setPosition(project->timeAt(tick));
    }

    void applyLoop()
    {
        auto& transport = project->edit->getTransport();
        if (looping)
            transport.setLoopRange({project->timeAt(loopStart), project->timeAt(loopEnd)});
        transport.looping = looping;
    }

    RuntimeTrack* findTrack(std::uint32_t id)
    {
        auto it = project->tracks.find(id);
        return it == project->tracks.end() ? nullptr : &it->second;
    }

    std::vector<std::shared_ptr<te::MidiInputDevice>> midiInputs()
    {
        auto devices = engine.getDeviceManager().getMidiInDevices();
        std::erase_if(devices, [this](const auto& device) {
            const bool selectedType = hosted ? te::HostedAudioDeviceInterface::isHostedMidiInputDevice(*device)
                : device->getDeviceType() == te::InputDevice::physicalMidiDevice;
            if (device->getDeviceID() == computerMidiDeviceId())
                return false;
            if (hosted && selectedType && !device->isEnabled())
                device->setEnabled(true);
            return !selectedType || (device->isEnabled() && !device->isAvailableToEdit());
        });
        return devices;
    }

    void startRecordingTransport(Recording& take, tracktion::TimePosition start, std::uint32_t countIn)
    {
        auto& edit = *project->edit;
        take.start = start;
        take.countIn = countIn > 0;
        clearLiveNotes();
        if (hosted)
            take.transport.ensureContextAllocated();
        if (take.loopEnd) take.transport.setLoopRange({start, project->timeAt(take.loopEnd)});
        take.transport.looping = take.loopEnd != 0;
        take.transport.setPosition(start);
        auto& sequence = edit.tempoSequence;
        const auto beats = sequence.getTimeSigAt(start).numerator.get() * static_cast<int>(countIn);
        edit.setCountInBeatsOverride(beats);
        if (hosted)
        {
            // 连续从同一位置录音时缓存属性不变，必须显式投递跳转再让虚拟设备处理它。
            if (auto* context = take.transport.getCurrentPlaybackContext())
                context->postPosition(start);
            juce::AudioBuffer<float> silence(testOutputs, testBlock);
            silence.clear();
            juce::MidiBuffer midi;
            engine.getDeviceManager().getHostedAudioDeviceInterface().processBlock(silence, midi);
        }
        if (!hosted && !take.midiDevice)
        {
            auto& dm = engine.getDeviceManager().deviceManager;
            auto* device = dm.getCurrentAudioDevice();
            initialXruns = device ? device->getXRunCount() : -1;
            initialOverloads = dm.getXRunCount();
        }
        take.transport.record(false, false);
    }

    void restoreMidiRecording(Recording& take)
    {
        auto& device = *take.midiDevice;
        for (auto* input : project->edit->getAllInputDevices())
            if (&input->getInputDevice() == &device)
            {
                input->removeConsumer(&take);
                releaseComputerRecordingNotes(&take);
                input->setRecordingEnabled(take.track, false);
                (void) input->removeTarget(take.track, nullptr);
                break;
            }
        device.setMonitorMode(take.monitor);
        device.mergeRecordings = take.merge;
        device.replaceExistingClips = take.replace;
        device.recordToNoteAutomation = take.expression;
        device.quantisation.setType(take.quantisation);
        clearLiveNotes();
        restoreRecordingDevice(true);
    }

    bool openRecordingInput()
    {
        auto& devices = engine.getDeviceManager();
        auto& manager = devices.deviceManager;
        if (!hosted)
        {
            auto* current = manager.getCurrentAudioDevice();
            if (!current || current->getActiveInputChannels().isZero())
            {
                if (hasDeviceConfig) return false;
                auto* type = manager.getCurrentDeviceTypeObject();
                if (!type)
                    return false;
                auto setup = manager.getAudioDeviceSetup();
                const auto names = type->getDeviceNames(true);
                const auto index = type->getDefaultDeviceIndex(true);
                if (index < 0 || index >= names.size())
                    return false;
                setup.inputDeviceName = names[index];
                setup.useDefaultInputChannels = false;
                setup.inputChannels.clear();
                setup.inputChannels.setBit(0);
                previousRecordingSetup = manager.getAudioDeviceSetup();
                if (manager.setAudioDeviceSetup(setup, false).isNotEmpty())
                    return false;
            }
        }
        devices.rescanWaveDeviceList();
        devices.dispatchPendingUpdates();
        return devices.getNumWaveInDevices() > 0;
    }

    void restoreRecordingDevice(bool keepInputs = false)
    {
        project->edit->setCountInBeatsOverride(0);
        project->edit->setClickTrackRange({});
        auto& manager = engine.getDeviceManager();
        if (auto interval = std::exchange(midiScanInterval, std::nullopt))
            manager.setMidiDeviceScanIntervalSeconds(*interval);
        if (keepInputs)
        {
            applyLoop();
            return;
        }
        for (auto& [_, cue] : cueTracks)
            cue->edit.deleteTrack(cue.get());
        cueTracks.clear();
        for (auto* graph : {project.get(), otherEdit.get()})
            if (graph)
                for (auto& [_, track] : graph->tracks)
                    if (track.cueSend) std::exchange(track.cueSend, {})->deleteFromParent();
        auto& inputs = static_cast<DeviceBehaviour&>(engine.getEngineBehaviour()).routedInputs;
        if (!inputs.empty())
        {
            inputs.clear();
            manager.rescanWaveDeviceList();
            manager.dispatchPendingUpdates();
        }
        if (auto setup = std::exchange(previousRecordingSetup, std::nullopt))
        {
            auto& devices = engine.getDeviceManager();
            (void) devices.deviceManager.setAudioDeviceSetup(*setup, false);
            devices.rescanWaveDeviceList();
            devices.dispatchPendingUpdates();
        }
        applyLoop();
    }

    PluginSlot* findSlot(std::uint32_t id, std::uint32_t instrument)
    {
        if (id == 0 && instrument != 0)
            return project->master.pluginSlot(instrument);
        if (auto* track = findTrack(id))
            return track->pluginSlot(instrument);
        return nullptr;
    }

    juce::ScopedJuceInitialiser_GUI juce;
    te::Engine engine;
    te::BandlimitedWaveLookupTables::Ptr renderWaves;
    std::unique_ptr<ProjectEdit> project;
    // 差分播放只占用一个独立 Edit。来回切换时保留原有插件、采样器和播放图。
    std::unique_ptr<ProjectEdit> otherEdit;
    bool playingDifference = false;
    bool hosted;
    bool hasDeviceConfig = false;
    bool looping = false;
    std::uint32_t loopStart = 0, loopEnd = 0;
    LevelReader masterLevel;
    LevelReader previewLevel;
    // 只保留最近四个音色，复用采样和插件实例，把已停止的试听与正式工程分开。
    std::vector<std::pair<juce::String, std::unique_ptr<ProjectEdit>>> previewCache;
    ProjectEdit* activePreview = nullptr;
    juce::String response;
    std::unique_ptr<PendingExport> pendingExport;
    std::unique_ptr<Recording> recording;
    std::unordered_set<int> computerRecordingPitches;
    std::optional<juce::AudioDeviceManager::AudioDeviceSetup> previousRecordingSetup;
    // 采集身份在开启写入器前交给 Rust，供异常退出后找回原始文件。
    juce::String captureTag;
    int calibrationFrames = 0;
    int initialXruns = -1, lastXruns = -1;
    int initialOverloads = -1, lastOverloads = -1;
    // 输入所属轨、伴奏源轨（0 为直监听）、设备输出对。
    std::map<std::tuple<std::uint32_t,std::uint32_t,std::uint32_t>, te::AudioTrack::Ptr> cueTracks;
    std::optional<int> midiScanInterval;
    struct WaveformScan
    {
        std::unique_ptr<te::SmartThumbnail> thumbnail;
        std::chrono::steady_clock::time_point lastRead;
    };
    juce::Component waveformRepaintTarget;
    std::unordered_map<std::wstring, WaveformScan> waveformScans;
};
}

extern "C" __declspec(dllexport) Session* ma_create(const wchar_t* folder, std::uint32_t hostedThreads, const wchar_t* instruments) noexcept
{
    try { return new Session(folder, hostedThreads, instruments); }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) void ma_destroy(Session* session) noexcept
{
    delete session;
}

extern "C" __declspec(dllexport) void ma_pump_messages() noexcept
{
    // 命令行没有桌面事件循环，仍需要在 JUCE 所在线程处理设备和插件消息。
    MSG message{};
    for (int i = 0; i < 64 && PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE); ++i)
    {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
}

extern "C" __declspec(dllexport) const char* ma_slot_create_v2(Session* s, unsigned track, unsigned slot,
    const unsigned* laneIds, size_t laneCount) noexcept
{
    try
    {
        auto* device = s->engine.getDeviceManager().deviceManager.getCurrentAudioDevice();
        if (!device || !device->isOpen() || device->getCurrentSampleRate() <= 0
            || device->getCurrentBufferSizeSamples() > 8 * testBlock
            || s->playingDifference || s->recording || s->project->edit->getTransport().isPlaying()
            || (!track && !slot) || s->project->isolatedSlot(track,slot)) return nullptr;
        auto link=std::make_shared<slot_bridge::Link>(juce::String("Local\\BarStrideSlot-")+juce::Uuid().toString());
        if (laneCount > slot_bridge::maxLanes || !link->open(true)) return nullptr;
        link->data->laneCount = static_cast<unsigned>(laneCount);
        std::copy_n(laneIds, laneCount, link->data->laneIds);
        link->track=track;
        link->slot=slot;
        link->data->instrument=slot==0;
        link->data->sampleRate=device->getCurrentSampleRate();
        // 多槽虚拟走带允许加载失败的槽保留等延迟干声。加载成功后用实际补偿覆盖。
        link->callbackFrames = std::max(testBlock, device->getCurrentBufferSizeSamples());
        link->fixedDelay = slot_bridge::delayFor(0, link->callbackFrames.load());
        s->project->isolated.push_back(link);
        s->response=link->key;
        return s->response.toRawUTF8();
    }
    catch (...) {return nullptr;}
}

extern "C" __declspec(dllexport) unsigned ma_slot_release(Session* s, unsigned track, unsigned slot) noexcept
{
    // 原播放节点持有共享映射直到下一次同步完成，结束进程时仍可输出对齐干声。
    auto& project = s->playingDifference ? *s->otherEdit : *s->project;
    std::erase_if(project.isolated, [&](const auto& link) {
        return link->track == track && link->slot == slot;
    });
    return 1;
}

// 旧子进程已退出，虚拟走带在两次回调之间重置通信队列，保留播放图和干声延迟线。
extern "C" __declspec(dllexport) unsigned ma_slot_reset_worker_at(Session* s, unsigned track, unsigned slot) noexcept
{
    auto link=s->project->isolatedSlot(track,slot);
    if (!s->hosted || !link || !link->fixedDelay) return 0;
    auto& pipe=*link->data;
    pipe.ready=0;
    pipe.mmcss=0;
    pipe.inputChannels=pipe.outputChannels=0;
    pipe.processed=0;
    pipe.automated=0;
    pipe.request=pipe.applied=pipe.rejected=0;
    for (auto& block:pipe.blocks) block.state=0;
    link->next=0;
    link->sent=0;
    link->epochNote=link->epochWet=0;
    ++link->restarts;
    return 1;
}

extern "C" __declspec(dllexport) unsigned ma_slot_adjust(Session* s, unsigned track, unsigned slot,
    unsigned generation, unsigned sequence, unsigned parameter, unsigned value) noexcept
{
    auto link=s->project->isolatedSlot(track,slot);
    if (!link || value>1000000u || link->restarts!=generation || !sequence) return 0;
    auto& pipe=*link->data;
    if (!pipe.ready || pipe.request.load()!=pipe.applied.load() || sequence!=pipe.applied.load()+1) return 0;
    pipe.parameter=parameter;
    pipe.value=value;
    pipe.request.store(sequence,std::memory_order_release);
    return 1;
}

extern "C" __declspec(dllexport) unsigned ma_slot_ready_at(Session* s, unsigned track, unsigned slot) noexcept
{
    auto link=s->project->isolatedSlot(track,slot);
    if (!link || !link->data->ready.load()) return 0;
    const auto latency = link->data->latency.load();
    if (latency > slot_bridge::history - 14 * testBlock) return 0;
    link->fixedDelay = slot_bridge::delayFor(latency, link->callbackFrames.load());
    return 1;
}

extern "C" __declspec(dllexport) unsigned ma_slot_run(Session* s,const wchar_t* key,const wchar_t* path,
    const wchar_t* uid,const wchar_t* state,const unsigned* params,size_t count) noexcept
{
    try
    {
        slot_bridge::Link link{juce::String(key)};
        if (!s->hosted || !link.key.startsWith("Local\\BarStrideSlot-") || !link.open(false)) return 0;
        auto& data=*link.data;
        const bool instrument=data.instrument;
        slot_bridge::PlayHead playHead;
        PluginSlot fx;
        fx.plugin=createPlugin(*s->project->edit,s->project->factory,juce::String(path),instrument,
            BuiltinInstrument::synth,BuiltinEffect::none,fx.fallback,juce::String(uid));
        auto* instance=fx.instance();
        if (!instance || (state && *state && !restorePluginState(fx,juce::String(state)))) return 0;
        for (size_t i=0;i<count;++i)
        {
            auto* p=fx.externalParameter(params[2*i]);
            if (!p || params[2*i+1]>1000000u) return 0;
            p->setValueNotifyingHost(static_cast<float>(params[2*i+1])/parameterScale);
        }
        instance->disableNonMainBuses();
        const int ins = instance->getTotalNumInputChannels(), outs = instance->getTotalNumOutputChannels();
        if (outs < 1 || outs > 2 || ins > 2 || (instrument ? !instance->acceptsMidi() : !ins)) return 0;
        data.inputChannels = ins;
        data.outputChannels = outs;
        const auto channels = std::max(ins, outs);
        instance->setPlayHead(&playHead);
        instance->setRateAndBufferSizeDetails(data.sampleRate,testBlock);
        instance->prepareToPlay(data.sampleRate,testBlock);
        auto latency=static_cast<unsigned>(instance->getLatencySamples());
        if (latency>slot_bridge::history-14*testBlock) return 0;
        data.latency=latency;
        unsigned next=0, epoch=0;
        uint64_t expected=0, segment=0;
        juce::AudioBuffer<float> audio(channels,testBlock);
        juce::MidiBuffer midi;
        midi.ensureSize(slot_bridge::maxEvents*16+1024);
        juce::ScopedNoDenormals noDenormals;
        std::vector<juce::AudioProcessorParameter*> lanes;
        if (data.laneCount > slot_bridge::maxLanes) return 0;
        for (unsigned i = 0; i < data.laneCount; ++i)
        {
            auto* p = fx.externalParameter(data.laneIds[i]);
            if (!p || !p->isAutomatable()) return 0;
            lanes.push_back(p);
        }
        // 插件定时器和窗口消息可能阻塞，音频处理独立等待宿主事件。
        auto processing=std::async(std::launch::async,[&]() -> unsigned {
            juce::ScopedNoDenormals audioGuard;
            // VST3 的 reset 可能切换 setActive，只让隔离进程的处理线程等待自己的消息线程。
            auto resetPlugin=[&] {
                return juce::MessageManager::getInstance()->callFunctionOnMessageThread([](void* raw)->void* {
                    try { static_cast<juce::AudioProcessor*>(raw)->reset(); return raw; }
                    catch (...) { return nullptr; }
                },static_cast<juce::AudioProcessor*>(instance))!=nullptr;
            };
            if (instrument)
            {
                // 有些乐器在首次 processBlock 才装入音色，预热完成后再向宿主声明就绪。
                audio.clear();
                instance->processBlock(audio,midi);
                if (!resetPlugin()) return 0;
                latency=static_cast<unsigned>(instance->getLatencySamples());
                if (latency>slot_bridge::history-14*testBlock) return 0;
                data.latency=latency;
            }
            // 仅在隔离槽处理循环内参与系统音频调度。服务不可用时保持普通调度并回报。
            DWORD taskIndex = 0;
            const auto task = AvSetMmThreadCharacteristicsW(L"Pro Audio", &taskIndex);
            const juce::ScopeGuard releaseTask{[&] { if (task) AvRevertMmThreadCharacteristics(task); }};
            data.mmcss = task != nullptr;
            data.ready=1;
            for (;;)
            {
                auto& b=data.blocks[next%slot_bridge::capacity];
                if (b.state.load(std::memory_order_acquire)!=1)
                {
                    if (WaitForSingleObject(link.event,25)==WAIT_FAILED) return 0;
                    continue;
                }
                const auto seq=data.request.load(std::memory_order_acquire);
                if (seq!=data.applied.load())
                {
                    auto* p=fx.externalParameter(data.parameter.load());
                    if (p) p->setValueNotifyingHost(static_cast<float>(data.value.load())/parameterScale);
                    else data.rejected=seq;
                    data.applied.store(seq,std::memory_order_release);
                }
                const auto size=b.length;
                const auto start=b.start;
                if (size==0 || size>testBlock) return 0;
                playHead.position=b.position;
                const bool discontinuity=b.epoch!=epoch || start!=expected || b.panic;
                if (discontinuity)
                {
                    if ((expected!=0 || b.panic) && !resetPlugin()) return 0;
                    epoch=b.epoch;
                    segment=start;
                    ++data.resets;
                }
                expected=start+size;
                for (size_t i = 0; i < lanes.size(); ++i)
                {
                    const auto value = b.automation[i];
                    if (!(value >= 0.f && value <= 1.f)) return 0;
                    if (discontinuity || value != lanes[i]->getValue())
                    {
                        lanes[i]->setValueNotifyingHost(value);
                        ++data.automated;
                    }
                }
                audio.setSize(channels,static_cast<int>(size),false,false,true);
                if (ins == 1)
                {
                    audio.copyFrom(0,0,b.audio[0],static_cast<int>(size),0.5f);
                    audio.addFrom(0,0,b.audio[1],static_cast<int>(size),0.5f);
                    if (channels == 2) audio.clear(1,0,static_cast<int>(size));
                }
                else for (int i=0;i<channels;++i) audio.copyFrom(i,0,b.audio[i],static_cast<int>(size));
                midi.clear();
                if (instrument)
                {
                    if (discontinuity)
                        for (int channel=1;channel<=16;++channel)
                        {
                            midi.addEvent(juce::MidiMessage::controllerEvent(channel,64,0),0);
                            midi.addEvent(juce::MidiMessage::allSoundOff(channel),0);
                            midi.addEvent(juce::MidiMessage::allNotesOff(channel),0);
                        }
                    if (b.eventCount>slot_bridge::maxEvents) return 0;
                    for (unsigned i=0;i<b.eventCount;++i)
                    {
                        auto& msg=b.events[i];
                        if (!msg.size || msg.size>3 || msg.offset>=size) return 0;
                        midi.addEvent(msg.bytes,msg.size,msg.offset);
                    }
                }
                const auto started=std::chrono::steady_clock::now();
                instance->processBlock(audio,midi);
                const auto elapsed=std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now()-started).count();
                data.maxProcessUs=std::max(data.maxProcessUs.load(),static_cast<unsigned>(elapsed));
                latency=static_cast<unsigned>(instance->getLatencySamples());
                if (data.latency.exchange(latency)!=latency) {++data.changes;segment=start;}
                // 插件复位后的预热帧没有对应输入，保留该区间的对齐干声。
                b.warmup=static_cast<unsigned>(std::min<uint64_t>(size,latency-std::min<uint64_t>(latency,start-segment)));
                if (audio.getNumChannels()<outs || audio.getNumSamples()<static_cast<int>(size)) return 0;
                for (int i=0;i<2;++i) std::copy_n(audio.getReadPointer(i%outs),size,b.audio[i]);
                b.latency=latency;
                ++data.processed;
                b.state.store(2,std::memory_order_release);
                ++next;
            }
        });
        while (processing.wait_for(std::chrono::milliseconds(3))!=std::future_status::ready)
            ma_pump_messages();
        return processing.get();
    }
    catch (...) {return 0;}
}

// 仅在桌面初次打开时预读内置采样。工作线程不接触 Edit、设备、外部插件或播放对象。
extern "C" __declspec(dllexport) std::uint32_t ma_prepare_factory(
    Session* session, const std::uint32_t* types, size_t count) noexcept
{
    try
    {
        auto& project = *session->project;
        if (types && !project.loading.valid())
        {
            std::vector<std::pair<BuiltinInstrument, juce::File>> jobs;
            for (auto id : std::span(types, count))
            {
                const auto type = static_cast<BuiltinInstrument>(id);
                const auto spec = factorySfz(type);
                if (spec.file) jobs.emplace_back(type, factoryFile(project.factory, spec));
            }
            if (jobs.empty()) return 1;
            project.loading = std::async(std::launch::async, [jobs = std::move(jobs)] {
                SampleBank bank;
                for (const auto& [type, file] : jobs)
                {
                    if (!file.existsAsFile()) continue;
                    SampleSynth sampler{sfizz_create_synth(), sfizz_free};
                    if (SfzInstrument::loadSamples(sampler.get(), file, factorySfz(type).samples))
                        bank[type].push_back(std::move(sampler));
                }
                return bank;
            });
        }
        if (project.loading.valid())
        {
            if (project.loading.wait_for(std::chrono::seconds(0)) != std::future_status::ready) return 0;
            project.prepared = project.loading.get();
        }
    }
    catch (...) {} // 预读失败时沿用原加载、校验与音色降级流程。
    return 1;
}

static std::uint32_t setPlaybackProject(
    Session* session, const TrackView* values, size_t count, ProjectClock clock, bool difference) noexcept
{
    try
    {
        if (session->playingDifference != difference)
        {
            if (session->recording)
                return 0;
            if (!session->otherEdit)
                session->otherEdit = std::make_unique<ProjectEdit>(session->engine, session->project->factory, true);
            session->clearLiveNotes();
            session->project->edit->getTransport().stop(false, false);
            session->masterLevel.connect(nullptr);
            session->project.swap(session->otherEdit);
            session->playingDifference = difference;
        }
        auto& project = *session->project;
        auto& transport = project.edit->getTransport();
        const auto timingChanged = !project.clock.sameTiming(clock);
        const auto* playback = transport.getCurrentPlaybackContext();
        const auto position = transport.isPlaying() && playback ? playback->getPosition() : transport.getPosition();
        const auto tick = timingChanged ? project.tickAt(position.inSeconds()) : 0.0;
        // 初次建立播放上下文时填充序列，避免首个手势为未改动的片段再做一次排序。
        te::BarStrideMidiTable cache;
        const auto ready = project.replaceProject(values, count, clock, playback ? nullptr : &cache);
        project.prepared.clear();
        if (timingChanged)
        {
            if (session->looping)
                session->applyLoop();
            transport.setPosition(std::min(project.timeAt(tick), te::Edit::getMaximumEditEnd()));
        }
        const auto hasExternalEffect = [](const auto& chain) {
            return std::ranges::any_of(std::span(chain.effects, chain.effectCount),
                [](const auto& effect) { return effect.builtin == BuiltinEffect::none; });
        };
        if (ready && count != 0 && session->deviceReady() && !transport.getCurrentPlaybackContext()
            && (session->hosted || hasExternalEffect(clock) || std::any_of(values, values + count, [&](const TrackView& track) {
                return (track.bus == 0 && track.audio == 0) || hasExternalEffect(track);
            })))
        {
            // 虚拟设备须在泵送消息前初始化播放图。VST3 需要它报告延迟，MIDI 轨也要预先接通键盘。
            const juce::ScopedValueSetter scope(te::currentMidiTable, &cache);
            project.edit->dispatchPendingUpdatesSynchronously();
            transport.ensureContextAllocated();
        }
        return ready ? 1 : 2;
    }
    catch (...) { return 0; }
}

// 工作台已验证只有 MIDI 事件、乐句长度或片段位置变化。沿用当前路由和播放上下文。
extern "C" __declspec(dllexport) std::uint32_t ma_refresh_midi(
    Session* session, const TrackView* values, size_t count, ProjectClock clock) noexcept
{
    try
    {
        auto& project = *session->project;
        if (session->playingDifference || session->recording || !project.clock.sameTiming(clock)
            || project.tracks.size() != count)
            return 0;
        std::uint32_t audioEnd = 0;
        for (const auto& value : std::span(values, count))
        {
            const auto it = project.tracks.find(value.id);
            if (it == project.tracks.end() || it->second.audioClips.size() != value.audioClipCount
                || it->second.clips.size() != value.clipCount)
                return 0;
            // 可用素材投影可能在两次手势间切换音源或鼓垫映射。只有实际加载的身份未变才能复用。
            const auto& instrument = it->second.instrument;
            if (!value.bus && !value.audio && (instrument.path != juce::String(value.instrument)
                || instrument.classUid != juce::String(value.instrumentUid)
                || instrument.builtinInstrument != value.builtinInstrument))
                return 0;
            for (const auto& clip : std::span(value.audioClips, value.audioClipCount))
            {
                const auto item = it->second.audioClips.find(clip.id);
                if (item == it->second.audioClips.end() || !item->second
                    || item->second->getOriginalFile() != juce::File(juce::String(clip.path))
                    || !item->second->getOriginalFile().existsAsFile())
                    return 0;
                // 冻结件的播放时长会随工程末端截短，长度变化须重设音频节点。
                if (clip.frozen && item->second->getPosition().getLength()
                    != tracktion::TimeDuration::fromSeconds(double(clip.frames) / clip.sampleRate))
                    return 0;
                audioEnd = std::max(audioEnd, clip.end);
            }
        }
        project.endTick = audioEnd;
        te::BarStrideMidiTable cache;
        for (const auto& value : std::span(values, count))
            project.replaceMidi(project.tracks.at(value.id), value, &cache);
        const juce::ScopedValueSetter scope(te::currentMidiTable, &cache);
        // Tracktion 把片段变更延后到定时器，发布播放修订前必须完成处理。
        project.edit->dispatchPendingUpdatesSynchronously();
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_set_project(
    Session* session, const TrackView* values, size_t count, ProjectClock clock) noexcept
{
    return setPlaybackProject(session, values, count, clock, false);
}

extern "C" __declspec(dllexport) std::uint32_t ma_set_difference(
    Session* session, const TrackView* values, size_t count, ProjectClock clock) noexcept
{
    return setPlaybackProject(session, values, count, clock, true);
}

extern "C" __declspec(dllexport) std::uint32_t ma_release_audio_files(
    Session* session, const wchar_t* const* paths, size_t count) noexcept
{
    try
    {
        std::set<juce::File> files;
        for (size_t i = 0; i < count; ++i)
            files.emplace(juce::String(paths[i]));

        // 停止走带后节点仍可能持有文件，先释放实时图再卸载缓存片段。
        auto& project = *session->project;
        project.edit->getTransport().freePlaybackContext();
        for (auto& [id, runtime] : project.tracks)
        {
            std::erase_if(runtime.audioClips, [&](const auto& entry)
            {
                if (!files.contains(entry.second->getOriginalFile()))
                    return false;
                entry.second->removeFromParent();
                return true;
            });
        }
        std::erase_if(session->waveformScans, [&](const auto& entry)
        {
            return files.contains(juce::File(juce::String(entry.first.c_str())));
        });
        for (const auto& file : files)
            session->engine.getAudioFileManager().releaseFile(te::AudioFile(session->engine, file));
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_play(Session* session, std::uint32_t play, double tick) noexcept
{
    try
    {
        auto& transport = session->project->edit->getTransport();
        if (play && (!session->deviceReady() || (session->project->endTick == 0 && !session->looping)))
            return 0;
        if (!play)
        {
            session->clearLiveNotes();
            transport.stop(false, false);
        }
        if (tick >= 0.0)
        {
            if (play)
                session->clearLiveNotes();
            transport.setPosition(session->project->timeAt(tick));
        }
        if (play)
        {
            transport.ensureContextAllocated();
            transport.play(false);
            return transport.isPlaying() ? 1 : 0;
        }
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_start_instrument_preview(
    Session* session, const wchar_t* key, const TrackView* track, size_t count, ProjectClock clock) noexcept
{
    try
    {
        if (!session->deviceReady() || session->recording || count != 1)
            return 0;
        session->stopInstrumentPreview();
        auto& cache = session->previewCache;
        const juce::String identity(key);
        const auto found = std::ranges::find(cache, identity, [](const auto& entry) { return entry.first; });
        if (found == cache.end())
        {
            auto preview = std::make_unique<ProjectEdit>(session->engine, session->project->factory);
            if (!preview->replaceProject(track, count, clock) || preview->tracks.at(track->id).instrument.fallback)
                return 0;
            if (cache.size() == 4)
                cache.erase(cache.begin());
            cache.emplace_back(identity, std::move(preview));
        }
        else
        {
            std::rotate(found, found + 1, cache.end());
        }
        auto* preview = cache.back().second.get();
        auto& transport = preview->edit->getTransport();
        transport.ensureContextAllocated();
        transport.play(false);
        if (!transport.isPlaying())
            return 0;
        session->activePreview = preview;
        if (auto* context = transport.getCurrentPlaybackContext())
            session->previewLevel.connect(&context->masterLevels);
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) void ma_stop_instrument_preview(Session* session) noexcept
{
    try { session->stopInstrumentPreview(); } catch (...) {}
}

struct InstrumentPreviewState { std::uint32_t playing = 0; float peak = 0.0f; };

extern "C" __declspec(dllexport) InstrumentPreviewState ma_instrument_preview_state(Session* session) noexcept
{
    try
    {
        if (auto* preview = session->activePreview)
        {
            const auto& transport = preview->edit->getTransport();
            const auto* context = transport.getCurrentPlaybackContext();
            if (!session->deviceReady() || !transport.isPlaying() || !context
                || context->getPosition() >= preview->timeAt(preview->endTick))
            {
                session->stopInstrumentPreview();
                return {};
            }
            const auto level = session->previewLevel.read();
            return {1, std::max(level.left, level.right)};
        }
    }
    catch (...) {}
    return {};
}

extern "C" __declspec(dllexport) std::uint32_t ma_instrument_fallback(Session* session, std::uint32_t track) noexcept
{
    if (const auto* runtime = session->findTrack(track); runtime && runtime->instrument.fallback)
        return static_cast<std::uint32_t>(*runtime->instrument.fallback);
    return std::numeric_limits<std::uint32_t>::max();
}

extern "C" __declspec(dllexport) TransportState ma_state(Session* session) noexcept
{
    auto& transport = session->project->edit->getTransport();
    auto seconds = transport.getPosition().inSeconds();
    if (auto* context = transport.getCurrentPlaybackContext(); transport.isPlaying() && context)
    {
        // 自然停播等最后的隔离块播出，跳转排队时不能沿用上一段的可听位置。
        if (session->recording || session->project->isolated.empty())
            seconds = context->getPosition().inSeconds();
        else if (const auto target = context->getPendingPositionChange())
            seconds = target->inSeconds();
        else if (!context->isPlayPending())
            seconds = std::max(0.0, context->getAudibleTimelineTime().inSeconds());
    }
    if (transport.isPlaying() && !session->recording && session->looping && session->hosted
        && seconds >= session->project->timeAt(session->loopEnd).inSeconds())
    {
        const auto start = session->project->timeAt(session->loopStart);
        transport.setPosition(start);
        seconds = start.inSeconds();
    }
    else if (transport.isPlaying() && !session->looping && !session->recording
             && seconds >= session->project->timeAt(session->project->endTick).inSeconds())
    {
        session->stopAt(session->project->endTick);
        seconds = session->project->timeAt(session->project->endTick).inSeconds();
    }
    const bool active = session->recording && transport.isRecording()
        && (!session->recording->midiDevice || session->recording->midiDevice->isEnabled())
        && (session->recording->midiDevice || session->recording->checkWriters(*session->project->edit, false));
    const bool countingIn = active && session->recording->countIn
        && seconds < session->recording->start.inSeconds();
    return { session->project->tickAt(seconds),
             transport.isPlaying() ? 1u : 0u, session->deviceReady() ? 1u : 0u,
             active ? 1u : 0u, countingIn ? 1u : 0u };
}

struct CueRoute
{
    std::uint32_t output;
    std::int32_t db, pan;
    bool validLevel() const { return pan >= -100 && pan <= 100 && db >= -960 && db <= 60; }
    void apply(te::VolumeAndPanPlugin& fader) const
    {
        fader.setVolumeDb(static_cast<float>(db) * 0.1f);
        fader.setPan(static_cast<float>(pan) / 100.0f);
    }
};

struct PlaybackCue
{
    std::uint32_t track;
    CueRoute cue;
};

struct InputRoute
{
    std::uint32_t track, channel, stereo, armed, monitor;
    CueRoute primary;
    const CueRoute* cues;
    size_t count;
    const PlaybackCue* playback;
    size_t playbackCount;
    bool listening() const { return monitor == 2 || (monitor == 1 && armed); }
    bool eachCue(const auto& visit) const
    {
        for (const auto& p : std::span(playback, playbackCount))
            if (!visit(p.cue, p.track)) return false;
        if (!listening()) return true;
        if (primary.output != UINT32_MAX && !visit(primary, 0)) return false;
        for (const auto& c : std::span(cues, count))
            if (!visit(c, 0)) return false;
        return true;
    }
};

// 在工作台线程调整已接通的推子，不重扫设备、重建音频图或打断写盘。
extern "C" __declspec(dllexport) std::uint32_t ma_set_cue_levels(Session* session, const InputRoute* routes, size_t size) noexcept
{
    try
    {
        if (size > maxChannelCount) return 0;
        std::map<te::VolumeAndPanPlugin*, CueRoute> levels;
        for (const auto& r : std::span(routes, size))
        {
            if (r.count > 31 || r.playbackCount > session->cueTracks.size()) return 0;
            if (!r.eachCue([&](CueRoute c, std::uint32_t source) {
                auto it = session->cueTracks.find({r.track, source, c.output});
                if (it == session->cueTracks.end() || !c.validLevel()) return false;
                auto* fader = it->second->getVolumePlugin();
                return fader && levels.emplace(fader, c).second;
            })) return 0;
        }
        if (levels.size() != session->cueTracks.size()) return 0;
        for (auto [fader, cue] : levels) cue.apply(*fader);
        return 1;
    }
    catch (...) { return 0; }
}

static void disconnectInputs(Session& session)
{
    for (auto* input : session.project->edit->getAllInputDevices())
        if (input->getInputDevice().getDeviceType() == te::InputDevice::waveDevice)
            for (auto target : input->getTargets())
                (void) input->removeTarget(target, nullptr);
}

extern "C" __declspec(dllexport) const char* ma_prepare_capture(Session* session, int residual) noexcept
{
    if (session->recording) return nullptr;
    session->captureTag = juce::Uuid().toString();
    session->calibrationFrames = residual;
    return session->captureTag.toRawUTF8();
}

static void configureWriter(Session& session, te::WaveInputDevice& wave, juce::File folder, std::uint32_t owner)
{
    const auto rate = session.engine.getDeviceManager().getSampleRate();
    const auto& tag = session.captureTag;
    const auto prefix = tag.isEmpty() ? juce::Uuid().toString() : tag + "_" + juce::String(owner);
    wave.setFilenameMask(folder.getChildFile("take-" + prefix + "_%take%").getFullPathName());
    // 引擎另有设备和图延迟补偿，只叠加本机回环残差。
    const auto ms = rate > 0 && tag.isNotEmpty() ? session.calibrationFrames * 1000.0 / rate : 0.0;
    if (ms != wave.getRecordAdjustmentMs()) wave.setRecordAdjustmentMs(ms);
}

static juce::File recordingFolder(const wchar_t* folder)
{
    auto path = juce::String(folder);
    if (path.startsWith("\\\\?\\UNC\\"))
        path = "\\\\" + path.substring(8);
    else if (path.startsWith("\\\\?\\"))
        path = path.substring(4);
    return juce::File(path);
}

// 仅在用户显式设置监听或开始录音时连接输入。回放、离线渲染不读取设备路由。
extern "C" __declspec(dllexport) std::uint32_t ma_input_routes_v5(Session* session, const InputRoute* routes,
    std::size_t size, const wchar_t* folder, std::uint32_t start, std::uint32_t countIn, std::uint32_t loopEnd) noexcept
{
    try
    {
        const juce::ScopeGuard clearTag{[&] { if (folder) session->captureTag.clear(); }};
        if (session->recording || size > maxChannelCount)
            return 0;
        disconnectInputs(*session);
        session->restoreRecordingDevice();
        if (size == 0)
        {
            auto& transport = session->project->edit->getTransport();
            if (transport.getCurrentPlaybackContext()) transport.ensureContextAllocated(true);
            return 1;
        }
        bool ready = false;
        const juce::ScopeGuard cleanup{[&]
        {
            if (ready) return;
            if (session->recording)
                session->recording->transport.stop(true, false);
            session->recording.reset();
            disconnectInputs(*session);
            session->restoreRecordingDevice();
        }};
        if (!session->openRecordingInput())
            return 2;
        auto& devices = session->engine.getDeviceManager();
        auto* device = devices.deviceManager.getCurrentAudioDevice();
        if (!device) return 2;
        const auto count = static_cast<unsigned>(device->getActiveInputChannels().countNumberOfSetBits());
        const auto outputs = static_cast<unsigned>(device->getActiveOutputChannels().countNumberOfSetBits());
        const std::span<const InputRoute> plan(routes, size);
        auto& inputs = static_cast<DeviceBehaviour&>(session->engine.getEngineBehaviour()).routedInputs;
        std::unordered_set<std::uint32_t> targets;
        std::set<std::pair<std::uint32_t, std::uint32_t>> playback;
        const auto validPair = [&](CueRoute cue) {
            return cue.output >= 2 && cue.output < outputs && cue.output + 1 < outputs && cue.output % 2 == 0
                && cue.validLevel();
        };
        for (const auto& r : plan)
        {
            if (!session->findTrack(r.track) || !targets.insert(r.track).second || r.channel >= count
                || r.stereo > 1 || (r.stereo && (r.channel % 2 || r.channel + 1 >= count))
                || r.monitor > 2 || r.armed > 1) return 2;
            std::unordered_set<unsigned> used;
            const auto valid = [&](CueRoute cue) { return validPair(cue) && used.insert(cue.output).second; };
            if (r.count > 31 || (r.primary.output != UINT32_MAX && !valid(r.primary))
                || !std::ranges::all_of(std::span(r.cues, r.count), valid)) return 6;
            if (r.playbackCount > session->project->tracks.size() * 31) return 6;
            for (const auto& source : std::span(r.playback, r.playbackCount))
                if (!session->findTrack(source.track) || !validPair(source.cue)
                    || !playback.emplace(source.track, source.cue.output).second) return 6;
            const int channel = static_cast<int>(r.channel);
            inputs.emplace_back("BarStride Input " + juce::String(r.track), channel, r.stereo ? channel + 1 : -1, true);
        }
        devices.rescanWaveDeviceList();
        devices.dispatchPendingUpdates();
        if (devices.getNumWaveInDevices() != static_cast<int>(size)) return 2;
        auto& edit = *session->project->edit;
        auto& transport = edit.getTransport();
        transport.ensureContextAllocated();
        for (size_t i = 0; i < size; ++i)
        {
            const auto& r = plan[i];
            auto* wave = devices.getWaveInDevice(static_cast<int>(i));
            if (!wave || wave->getName() != inputs[i].name || wave->getChannels() != inputs[i].channels) return 2;
            const bool capture = folder && r.armed;
            const bool listen = r.listening();
            wave->setMonitorMode(listen ? te::InputDevice::MonitorMode::on : te::InputDevice::MonitorMode::off);
            auto id = session->findTrack(r.track)->track->itemID;
            std::vector<te::EditItemID> ears;
            auto addCue = [&](CueRoute c, std::uint32_t sourceId) -> bool
            {
                // 临时监听轨只进耳返。写盘仍取输入原声，正式工程按 owner 接收录音。
                auto* output = devices.getWaveOutDevice(static_cast<int>(c.output / 2));
                if (!output || !output->isEnabled() || output == devices.getDefaultWaveOutDevice()
                    || output->getChannels().size() != 2 || output->getChannels().front().indexInDevice != static_cast<int>(c.output)) return false;
                auto cue = edit.insertNewAudioTrack(te::TrackInsertPoint::getEndOfTracks(edit), nullptr);
                if (!cue) return false;
                session->cueTracks[{r.track, sourceId, c.output}] = cue;
                cue->getOutput().setOutputToDeviceID(output->getDeviceID());
                if (cue->getOutput().getOutputDevice(false) != output || !cue->getVolumePlugin()) return false;
                c.apply(*cue->getVolumePlugin());
                if (!sourceId)
                {
                    if (c.output == r.primary.output) id = cue->itemID;
                    else ears.push_back(cue->itemID);
                    return true;
                }
                // 同一伴奏只取一次效果后、推子前的信号，各耳返单独调音量和声像。
                auto* source = session->findTrack(sourceId);
                if (!source->cueSend)
                {
                    auto send = edit.getPluginCache().createNewPlugin(te::AuxSendPlugin::xmlTypeName, {});
                    auto* aux = dynamic_cast<te::AuxSendPlugin*>(send.get());
                    if (!aux) return false;
                    aux->busNumber = session->engine.getEngineBehaviour().getEditLimits().maxNumTracks
                        + static_cast<int>(session->cueTracks.size());
                    aux->setGainDb(0);
                    auto& chain = source->track->pluginList;
                    chain.insertPlugin(send, chain.indexOf(source->fader), nullptr);
                    if (chain.indexOf(send.get()) < 0) return false;
                    source->cueSend = send;
                }
                auto receive = edit.getPluginCache().createNewPlugin(te::AuxReturnPlugin::xmlTypeName, {});
                auto* aux = dynamic_cast<te::AuxReturnPlugin*>(receive.get());
                if (!aux) return false;
                aux->busNumber = static_cast<te::AuxSendPlugin&>(*source->cueSend).getBusNumber();
                cue->pluginList.insertPlugin(receive, 0, nullptr);
                if (cue->pluginList.indexOf(receive.get()) < 0) return false;
                return true;
            };
            if (!r.eachCue(addCue)) return 6;
            if (!capture && !listen) continue;
            te::InputDeviceInstance* input = nullptr;
            for (auto* candidate : edit.getAllInputDevices())
                if (&candidate->getInputDevice() == wave) input = candidate;
            if (!input) return 3;
            if (!input->setTarget(id, true, nullptr, 0)) return 4;
            for (auto ear : ears)
            {
                if (!input->setTarget(ear, false, nullptr, 0)) return 4;
                input->setRecordingEnabled(ear, false);
            }
            if (capture)
            {
                wave->setOutputFormat(juce::WavAudioFormat().getFormatName());
                wave->setBitDepth(24);
                wave->setRecordTriggerDb(-100.0f);
                configureWriter(*session, *wave, recordingFolder(folder), r.track);
                auto take = std::make_unique<Recording>(transport, id);
                take->owner = r.track;
                if (session->recording) session->recording->others.push_back(std::move(take));
                else session->recording = std::move(take);
            }
            input->setRecordingEnabled(id, capture);
        }
        // 输入目标的异步通知会重建监听节点，必须在启动写盘前完成。
        ma_pump_messages();
        edit.dispatchPendingUpdatesSynchronously();
        transport.ensureContextAllocated(true);
        if (folder)
        {
            if (!session->recording) return 0;
            // 重扫 MIDI 会销毁全部输入上下文，录制期间延后。
            session->midiScanInterval = devices.getMidiDeviceScanIntervalSeconds();
            devices.setMidiDeviceScanIntervalSeconds(0);
            session->recording->loopEnd = loopEnd;
            session->startRecordingTransport(*session->recording, session->project->timeAt(start), countIn);
            if (!transport.isRecording() || !session->recording->checkWriters(edit, true)) return 5;
        }
        ready = true;
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_record_start(
    Session* session, std::uint32_t track, double tick, std::uint32_t countIn, const wchar_t* assetFolder) noexcept
{
    try
    {
        auto* target = session->findTrack(track);
        const juce::ScopeGuard clearTag{[&] { session->captureTag.clear(); }};
        if (!target || session->recording || countIn > 2)
            return 0;
        const juce::ScopeGuard restore{[&]
        {
            if (!session->recording)
                session->restoreRecordingDevice();
        }};
        if (!session->openRecordingInput())
            return 2;
        auto& devices = session->engine.getDeviceManager();
        auto* wave = session->hasDeviceConfig ? devices.getDefaultWaveInDevice() : devices.getWaveInDevice(0);
        if (!wave)
            return 2;
        wave->setEnabled(true);
        wave->setMonitorMode(te::InputDevice::MonitorMode::off);
        wave->setOutputFormat(juce::WavAudioFormat().getFormatName());
        wave->setBitDepth(24);
        wave->setRecordTriggerDb(-100.0f);
        const auto folder = recordingFolder(assetFolder);
        configureWriter(*session, *wave, folder, track);
        devices.dispatchPendingUpdates();
        auto& edit = *session->project->edit;
        auto& transport = edit.getTransport();
        transport.ensureContextAllocated();
        for (auto* input : edit.getAllInputDevices())
        {
            if (&input->getInputDevice() != wave)
                continue;
            const auto id = target->track->itemID;
            if (!input->setTarget(id, true, nullptr, 0))
                return 0;
            input->setRecordingEnabled(id, true);
            session->recording = std::make_unique<Recording>(transport, id);
            session->startRecordingTransport(*session->recording, session->project->timeAt(tick), countIn);
            session->recording->checkWriters(edit, true);
            session->recording->file = input->getRecordingFile(id);
            if (transport.isRecording() && (countIn > 0 || session->recording->file.existsAsFile()))
                return 1;
            transport.stop(true, false);
            session->recording.reset();
            for (auto* current : edit.getAllInputDevices())
                if (&current->getInputDevice() == wave)
                    (void) current->removeTarget(id, nullptr);
            return 0;
        }
        return 2;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) const char* ma_finish_recording(Session* session, std::uint32_t cancel) noexcept
{
    try
    {
        if (!session->recording || session->recording->midiDevice)
            return nullptr;
        auto recording = std::move(session->recording);
        const auto* context = recording->transport.getCurrentPlaybackContext();
        const auto end = context && recording->transport.isPlaying() ? context->getPosition() : recording->transport.getPosition();
        const bool interrupted = !recording->checkWriters(*session->project->edit, false) || !recording->transport.isPlaying();
        const bool discard = cancel != 0;
        const bool countingIn = !interrupted && recording->countIn && end < recording->start;
        const juce::ScopeGuard restore{[&] { session->restoreRecordingDevice(); }};
        std::vector<Recording*> targets{recording.get()};
        for (auto& other : recording->others) targets.push_back(other.get());
        for (auto* input : session->project->edit->getAllInputDevices())
            for (auto* take : targets)
                if (auto file = input->getRecordingFile(take->track); file.existsAsFile()) take->file = file;
        if (!session->hosted)
        {
            auto& dm = session->engine.getDeviceManager().deviceManager;
            auto* device = dm.getCurrentAudioDevice();
            const auto delta = [](int before, int after) { return before < 0 || after < before ? -1 : after - before; };
            session->lastXruns = delta(session->initialXruns, device && !interrupted ? device->getXRunCount() : -1);
            session->lastOverloads = delta(session->initialOverloads, device && !interrupted ? dm.getXRunCount() : -1);
        }
        recording->transport.stopRecording(discard);
        recording->transport.stop(false, false);
        disconnectInputs(*session);
        juce::Array<juce::var> clips;
        bool complete = !interrupted;
        for (auto* take : targets)
        {
            const auto position = take->clip ? take->clip->getPosition()
                : te::ClipPosition{{recording->start, std::max(recording->start, end)}, {}};
            juce::Array<juce::File> files;
            files.add(take->clip ? take->clip->getOriginalFile() : take->file);
            // 无 Tracktion Project 时 TAKE 存直接文件引用，末尾还会重复首遍。
            if (take->clip && recording->loopEnd)
                for (auto node : take->clip->state.getChildWithName(te::IDs::TAKES))
                    if (node.hasType(te::IDs::TAKE))
                        files.addIfNotAlreadyThere(te::SourceFileReference(*session->project->edit, node, te::IDs::source).getFile());
            int pass = 0;
            if (!take->clip && recording->loopEnd) complete = false;
            for (const auto& file : files)
            {
                ++pass;
                if (discard) { (void) file.deleteFile(); continue; }
                auto reader = openWav(file.createInputStream());
                if (!reader || reader->sampleRate <= 0.0 || reader->lengthInSamples <= 0) { complete = false; continue; }
                const auto start = std::max(recording->start, position.getStart());
                const auto offset = std::max<juce::int64>(0, std::llround((position.getOffset() + (start - position.getStart())).inSeconds() * reader->sampleRate));
                // 播放头停在最后一块的起点。WAV 已扣除设备延迟并按遍拆分，显式补录终点由工作台裁切。
                const auto frames = reader->lengthInSamples - offset;
                if (frames <= 0) { complete = false; continue; }
                juce::DynamicObject::Ptr data = new juce::DynamicObject;
                data->setProperty("id", 0);
                data->setProperty("start", static_cast<int>(std::round(session->project->tickAt(start.inSeconds()))));
                data->setProperty("file", file.getFileName());
                data->setProperty("sample_rate", static_cast<int>(reader->sampleRate));
                data->setProperty("source_frames", reader->lengthInSamples);
                data->setProperty("offset", offset);
                data->setProperty("frames", frames);
                if (take->owner)
                {
                    juce::Array<juce::var> row;
                    row.add(static_cast<juce::int64>(take->owner));
                    row.add(pass);
                    row.add(juce::var(data.get()));
                    clips.add(juce::var(row));
                }
                else clips.add(juce::var(data.get()));
            }
            if (take->clip) take->clip->removeFromParent();
        }
        if (discard || (countingIn && clips.isEmpty())) return "null";
        if (clips.isEmpty()) return nullptr;
        session->response = juce::JSON::toString(recording->owner
            ? juce::var(juce::Array<juce::var>{juce::var(clips), complete}) : juce::var(juce::Array<juce::var>{clips[0],complete}), true);
        return session->response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_set_metronome(Session* session, std::uint32_t enabled) noexcept
{
    try
    {
        auto& edit = *session->project->edit;
        edit.clickTrackEmphasiseBars = true;
        edit.clickTrackEnabled = enabled != 0;
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) const char* ma_midi_inputs(Session* session) noexcept
{
    try
    {
        juce::Array<juce::var> choices;
        for (const auto& device : session->midiInputs())
        {
            juce::DynamicObject::Ptr item = new juce::DynamicObject;
            const auto id = device->getDeviceID();
            const bool computer = id == computerMidiDeviceId();
            item->setProperty("id", computer ? juce::String(computerMidiId) : id);
            item->setProperty("name", computer ? juce::String::fromUTF8("电脑键盘") : device->getName());
            choices.add(juce::var(item.get()));
        }
        session->response = juce::JSON::toString(juce::var(choices), true);
        return session->response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_midi_record_start_v2(Session* session, std::uint32_t track,
    std::uint32_t start, std::uint32_t countIn, const wchar_t* deviceId, std::uint32_t mpe) noexcept
{
    try
    {
        auto* target = session->findTrack(track);
        if (!target || session->recording || countIn > 2 || !session->deviceReady())
            return 0;
        const auto devices = session->midiInputs();
        const juce::String inputId(deviceId);
        const auto nativeId = inputId == computerMidiId ? computerMidiDeviceId() : inputId;
        const auto selected = std::find_if(devices.begin(), devices.end(), [&](const auto& device) {
            return device->getDeviceID() == nativeId;
        });
        if (selected == devices.end())
            return 2;
        auto& device = **selected;
        if (!device.isEnabled())
        {
            device.setEnabled(true);
            session->engine.getDeviceManager().rescanMidiDeviceListImmediately();
            if (!device.isAvailableToEdit())
                return 2;
        }
        auto& edit = *session->project->edit;
        auto& transport = edit.getTransport();
        const auto id = target->track->itemID;
        transport.ensureContextAllocated();
        auto inputs = edit.getAllInputDevices();
        const auto route = std::find_if(inputs.begin(), inputs.end(), [&](auto* input) {
            return &input->getInputDevice() == &device;
        });
        if (route == inputs.end())
            return 2;
        auto take = std::make_unique<Recording>(transport, id);
        take->midiDevice = *selected;
        take->monitor = device.getMonitorMode();
        take->merge = device.mergeRecordings;
        take->replace = device.replaceExistingClips;
        take->expression = device.recordToNoteAutomation;
        take->quantisation = device.quantisation.getType(false);
        const juce::ScopeGuard restore{[&] {
            if (take)
            {
                transport.stop(true, false);
                for (auto* clip : take->midiClips)
                    clip->removeFromParent();
                session->restoreMidiRecording(*take);
            }
        }};
        device.setMonitorMode(te::InputDevice::MonitorMode::automatic);
        // 暂态工程单独生成 take，正式工程只由 Rust 提交。
        device.mergeRecordings = false;
        device.replaceExistingClips = false;
        device.recordToNoteAutomation = false;
        device.quantisation.setType(te::QuantisationType::getDefaultType(false));
        if (!(*route)->setTarget(id, true, nullptr, 0))
            return 0;
        (*route)->setRecordingEnabled(id, true);
        take->recordMPE = mpe != 0;
        take->midiChannel = mpe ? 0 : target->midiChannel;
        take->midiEvents.reserve(4096);
        (*route)->addConsumer(take.get());
        edit.clickTrackEmphasiseBars = true;
        session->startRecordingTransport(*take, session->project->timeAt(start), countIn);
        if (!transport.isRecording())
            return 0;
        session->recording = std::move(take);
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) const char* ma_midi_record_stop(Session* session) noexcept
{
    try
    {
        if (!session->recording || !session->recording->midiDevice)
            return nullptr;
        auto take = std::move(session->recording);
        const juce::ScopeGuard restore{[&] {
            for (auto* clip : take->midiClips)
                clip->removeFromParent();
            session->restoreMidiRecording(*take);
        }};
        auto* context = take->transport.getCurrentPlaybackContext();
        const auto end = take->transport.isPlaying() && context
            ? context->getPosition() : take->transport.getPosition();
        take->transport.stopRecording(true);
        take->transport.stop(false, false);
        const auto tick = [&](double seconds) { return std::llround(session->project->tickAt(seconds)); };
        const auto start = tick(take->start.inSeconds());
        const auto length = std::max(0LL, tick(end.inSeconds()) - start);
        if (length == 0)
            return "null";
        juce::Array<juce::var> notes, controls, rawMPE;
        std::vector<std::tuple<long long, int, int>> ordered;
        std::map<std::pair<int, int>, std::pair<long long, int>> playing;
        const auto appendNote = [&](int pitch, const std::pair<long long, int>& held, long long finish) {
            const auto [begin, velocity] = held;
            juce::DynamicObject::Ptr item = new juce::DynamicObject;
            item->setProperty("id", 0);
            item->setProperty("start", static_cast<int>(begin));
            item->setProperty("length", static_cast<int>(std::clamp(finish, begin + 1, length) - begin));
            item->setProperty("pitch", pitch);
            item->setProperty("velocity", velocity);
            notes.add(juce::var(item.get()));
        };
        {
            const juce::ScopedLock lock(take->midiMutex);
            for (const auto& message : take->midiEvents)
            {
                const auto position = tick(message.getTimeStamp()) - start;
                if (position < 0 || (position >= length && !(take->recordMPE && position==length && message.isNoteOff())))
                    continue;
                if (take->recordMPE)
                {
                    const auto bytes=message.getRawData();
                    rawMPE.add(juce::var(juce::Array<juce::var>{static_cast<int>(position), static_cast<int>(bytes[0]),
                        static_cast<int>(bytes[1]), message.getRawDataSize()>2 ? static_cast<int>(bytes[2]) : 0}));
                    if (message.isChannelPressure()) continue;
                }
                if (message.isNoteOnOrOff())
                {
                    const auto key = std::pair{message.getChannel(), message.getNoteNumber()};
                    if (const auto held = playing.find(key); held != playing.end())
                    {
                        appendNote(key.second, held->second, position);
                        playing.erase(held);
                    }
                    if (message.isNoteOn())
                        playing.emplace(key, std::pair{position, static_cast<int>(message.getVelocity())});
                }
                else if (message.isProgramChange())
                    ordered.emplace_back(position, te::MidiControllerEvent::programChangeType, message.getProgramChangeNumber());
                else if (message.isPitchWheel())
                    ordered.emplace_back(position, te::MidiControllerEvent::pitchWheelType, message.getPitchWheelValue());
                else
                    ordered.emplace_back(position, message.getControllerNumber(), message.getControllerValue());
            }
        }
        for (const auto& [key, held] : playing)
            appendNote(key.second, held, length);
        for (const auto& [position, type, raw] : ordered)
        {
            if (type != te::MidiControllerEvent::pitchWheelType && type != te::MidiControllerEvent::programChangeType && (type < 0 || type >= 120)) continue;
            const juce::String controller = type == te::MidiControllerEvent::pitchWheelType
                ? juce::String("pitch_bend") : type == te::MidiControllerEvent::programChangeType ? juce::String("program") : "cc" + juce::String(type);
            juce::DynamicObject::Ptr item = new juce::DynamicObject;
            item->setProperty("tick", static_cast<int>(position));
            item->setProperty("controller", controller);
            item->setProperty("value", raw);
            controls.add(juce::var(item.get()));
        }
        if (notes.isEmpty() && controls.isEmpty())
            return "null";
        juce::DynamicObject::Ptr data = new juce::DynamicObject;
        data->setProperty("length", static_cast<int>(length));
        data->setProperty("notes", juce::var(notes));
        data->setProperty("controls", juce::var(controls));
        if (take->recordMPE) data->setProperty("raw_mpe", juce::var(rawMPE));
        session->response = juce::JSON::toString(juce::var(data.get()), true);
        return session->response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_read_midi(const wchar_t* path) noexcept
{
    try
    {
        auto input = juce::File(juce::String(path)).createInputStream();
        juce::MidiFile midi;
        int format = -1;
        if (!input || !midi.readFrom(*input, false, &format) || format < 0 || format > 1
            || midi.getTimeFormat() <= 0 || midi.getNumTracks() <= 0
            || (format == 0 && midi.getNumTracks() != 1))
            return nullptr;
        juce::Array<juce::var> tracks;
        for (int index = 0; index < midi.getNumTracks(); ++index)
        {
            juce::String name;
            juce::Array<juce::var> events;
            for (const auto* event : *midi.getTrack(index))
            {
                const auto& message = event->message;
                if (message.isTrackNameEvent() && name.isEmpty())
                    name = message.getTextFromTextMetaEvent();
                if (message.isTextMetaEvent())
                    continue;
                const auto position = message.getTimeStamp();
                if (position < 0 || position > std::numeric_limits<std::uint32_t>::max())
                    return nullptr;
                const char* kind = "unsupported";
                int value = 0, extra = 0;
                if (message.isNoteOn())
                {
                    kind = "note_on";
                    value = message.getNoteNumber();
                    extra = message.getVelocity();
                }
                else if (message.isNoteOff())
                {
                    kind = "note_off";
                    value = message.getNoteNumber();
                    extra = message.getVelocity();
                }
                else if (message.isChannelPressure())
                {
                    kind = "pressure";
                    value = message.getChannelPressureValue();
                }
                else if (message.isController())
                {
                    kind = "control";
                    value = message.getControllerNumber();
                    extra = message.getControllerValue();
                }
                else if (message.isPitchWheel())
                {
                    kind = "pitch_bend";
                    value = message.getPitchWheelValue();
                }
                else if (message.isProgramChange())
                {
                    kind = "program";
                    value = message.getProgramChangeNumber();
                }
                else if (message.isEndOfTrackMetaEvent())
                    kind = "end";
                else if (message.isTempoMetaEvent() && message.getMetaEventLength() == 3)
                {
                    kind = "tempo";
                    value = juce::roundToInt(message.getTempoSecondsPerQuarterNote() * 1000000.0);
                }
                else if (message.isTimeSignatureMetaEvent() && message.getMetaEventLength() == 4
                         && message.getMetaEventData()[1] < 31)
                {
                    kind = "meter";
                    message.getTimeSignatureInfo(value, extra);
                }
                juce::DynamicObject::Ptr item = new juce::DynamicObject;
                item->setProperty("tick", static_cast<juce::int64>(position));
                const auto channel = message.getChannel();
                item->setProperty("channel", channel > 0 ? juce::var(channel) : juce::var());
                item->setProperty("kind", kind);
                item->setProperty("value", value);
                item->setProperty("extra", extra);
                events.add(juce::var(item.get()));
            }
            juce::DynamicObject::Ptr track = new juce::DynamicObject;
            track->setProperty("name", name);
            track->setProperty("events", juce::var(events));
            tracks.add(juce::var(track.get()));
        }
        juce::DynamicObject::Ptr result = new juce::DynamicObject;
        result->setProperty("division", midi.getTimeFormat());
        result->setProperty("tracks", juce::var(tracks));
        static thread_local juce::String response;
        response = juce::JSON::toString(juce::var(result.get()), true);
        return response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) std::uint64_t ma_read_wav(const wchar_t* path, std::uint32_t* sampleRate) noexcept
{
    try
    {
        const auto reader = openImportWav(juce::File(juce::String(path)));
        if (!reader || reader->sampleRate < 8000 || reader->sampleRate > 384000
            || reader->numChannels > 2 || reader->lengthInSamples <= 0
            || (reader->bitsPerSample != 8 && reader->bitsPerSample != 16
                && reader->bitsPerSample != 24 && reader->bitsPerSample != 32))
            return 0;
        *sampleRate = static_cast<std::uint32_t>(reader->sampleRate);
        return static_cast<std::uint64_t>(reader->lengthInSamples);
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_seek(Session* session, double tick) noexcept
{
    try
    {
        if (!std::isfinite(tick) || tick < 0)
            return 0;
        session->clearLiveNotes();
        for (auto& link : session->project->isolated)
        {
            link->epochInput=link->epochOutput=link->epochWet=0;
            ++link->epoch;
        }
        session->project->edit->getTransport().setPosition(session->project->timeAt(tick));
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_set_loop(
    Session* session, std::uint32_t enabled, std::uint32_t start, std::uint32_t end) noexcept
{
    try
    {
        if (enabled && start >= end)
            return 0;
        session->looping = enabled != 0;
        session->loopStart = start;
        session->loopEnd = end;
        session->applyLoop();
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_preview_note(
    Session* session, std::uint32_t trackId, std::uint32_t pitch, std::uint32_t velocity, std::uint32_t on) noexcept
{
    try
    {
        auto* runtime = session->findTrack(trackId);
        if (!runtime || pitch > 127 || (on && (velocity < 1 || velocity > 127 || !session->deviceReady())))
            return 0;
        auto& transport = session->project->edit->getTransport();
        transport.ensureContextAllocated();
        const auto key = static_cast<int>(pitch);
        if (runtime->previewPitches.erase(key) != 0)
            runtime->track->injectLiveMidiMessage(juce::MidiMessage::noteOff(runtime->outputChannel(), key), {});
        if (on)
        {
            runtime->track->injectLiveMidiMessage(
                juce::MidiMessage::noteOn(runtime->outputChannel(), key, static_cast<juce::uint8>(velocity)), {});
            runtime->previewPitches.insert(key);
        }
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_computer_midi_note(
    Session* session, std::uint32_t trackId, std::uint32_t pitch, std::uint32_t velocity) noexcept
{
    try
    {
        if (pitch > 127 || velocity > 127)
            return 0;
        auto* runtime = session->findTrack(trackId);
        if (!runtime)
            return velocity == 0 ? 1 : 0;
        auto* recording = session->recording.get();
        if (!recording)
            return ma_preview_note(session, trackId, pitch, velocity, velocity != 0);
        auto* input = recording->midiDevice.get();
        if (!input || recording->track != runtime->track->itemID || input->getDeviceID() != computerMidiDeviceId())
            return 1;
        const auto key = static_cast<int>(pitch);
        if (velocity == 0)
        {
            if (session->computerRecordingPitches.erase(key))
                input->handleIncomingMidiMessage(nullptr, juce::MidiMessage::noteOff(runtime->outputChannel(), key));
        }
        else if (session->computerRecordingPitches.insert(key).second)
        {
            input->handleIncomingMidiMessage(nullptr, juce::MidiMessage::noteOn(runtime->outputChannel(), key, static_cast<juce::uint8>(velocity)));
        }
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_all_notes_off(Session* session, std::uint32_t trackId) noexcept
{
    try
    {
        const auto* track = session->findTrack(trackId);
        if (trackId == 0 || (track && session->recording && session->recording->track == track->track->itemID))
            session->releaseComputerRecordingNotes(session->recording.get());
        for (auto& [id, track] : session->project->tracks)
            if (trackId == 0 || trackId == id)
                track.stopPreview();
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) StereoLevel ma_stereo_level(Session* session, std::uint32_t trackId) noexcept
{
    try
    {
        if (trackId == 0)
        {
            auto* context = session->project->edit->getTransport().getCurrentPlaybackContext();
            session->masterLevel.connect(context ? &context->masterLevels : nullptr);
            return session->masterLevel.read();
        }
        if (auto* track = session->findTrack(trackId))
            return track->level.read();
    }
    catch (...) {}
    return {};
}

extern "C" __declspec(dllexport) MasterMeter ma_master_meter(Session* session) noexcept
{
    return session->project->masterOutput->read();
}

extern "C" __declspec(dllexport) std::uint32_t ma_reopen_device(Session* session) noexcept
{
    try
    {
        session->stopInstrumentPreview();
        for (auto& [id, track] : session->project->tracks)
            if (track.instrument.fallback)
                track.instrument.builtinInstrument = BuiltinInstrument::synth;
        if (!session->hosted)
        {
            auto& devices = session->engine.getDeviceManager();
            auto& manager = devices.deviceManager;
            manager.closeAudioDevice();
            manager.restartLastAudioDevice();
            if (!session->deviceReady())
                devices.initialise(0, 2);
            devices.dispatchPendingUpdates();
        }
        return session->deviceReady() ? 1 : 0;
    }
    catch (...) { return 0; }
}

namespace
{
using Microsoft::WRL::ComPtr;

struct ComApartment
{
    HRESULT result = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    ~ComApartment() { if (SUCCEEDED(result)) CoUninitialize(); }
};

juce::File filesystemItem(IShellItem* item)
{
    PWSTR path = nullptr;
    if (!item || FAILED(item->GetDisplayName(SIGDN_FILESYSPATH, &path)))
        return {};
    std::unique_ptr<WCHAR, decltype(&CoTaskMemFree)> owned(path, CoTaskMemFree);
    return juce::File(juce::String(path));
}

ComPtr<IFileOpenDialog> openFileDialog(const wchar_t* title, const COMDLG_FILTERSPEC& type)
{
    ComPtr<IFileOpenDialog> dialog;
    if (FAILED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(dialog.GetAddressOf()))))
        return {};
    FILEOPENDIALOGOPTIONS flags{};
    if (FAILED(dialog->GetOptions(&flags))
        || FAILED(dialog->SetOptions(flags | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_DONTADDTORECENT))
        || FAILED(dialog->SetTitle(title))
        || FAILED(dialog->SetFileTypes(1, &type)))
        return {};
    return dialog;
}

class Vst3Choice final : public Microsoft::WRL::RuntimeClass<
    Microsoft::WRL::RuntimeClassFlags<Microsoft::WRL::ClassicCom>, IFileDialogEvents>
{
public:
    STDMETHODIMP OnFolderChanging(IFileDialog* dialog, IShellItem* target) noexcept override
    {
        try
        {
            const auto folder = filesystemItem(target);
            // Windows 的文件模式会进入目录包，选择 .vst3 时直接返回包路径。
            if (folder.isDirectory() && folder.hasFileExtension(".vst3"))
            {
                selected = folder;
                if (SUCCEEDED(dialog->Close(S_OK)))
                    return E_ABORT;
                selected = {};
            }
        }
        catch (...) { return E_FAIL; }
        return S_OK;
    }

    STDMETHODIMP OnFileOk(IFileDialog* dialog) noexcept override
    {
        try
        {
            ComPtr<IShellItem> item;
            if (SUCCEEDED(dialog->GetResult(item.GetAddressOf())))
            {
                const auto file = filesystemItem(item.Get());
                if (file.exists() && file.hasFileExtension(".vst3"))
                {
                    selected = file;
                    return S_OK;
                }
            }
            MessageBoxW(GetActiveWindow(), L"请选择已存在的 VST3 文件或目录包。", L"选择 VST3", MB_ICONINFORMATION);
            return S_FALSE;
        }
        catch (...) { return E_FAIL; }
    }

    STDMETHODIMP OnFolderChange(IFileDialog*) noexcept override { return S_OK; }
    STDMETHODIMP OnSelectionChange(IFileDialog*) noexcept override { return S_OK; }
    STDMETHODIMP OnTypeChange(IFileDialog*) noexcept override { return S_OK; }
    STDMETHODIMP OnShareViolation(IFileDialog*, IShellItem*, FDE_SHAREVIOLATION_RESPONSE*) noexcept override { return E_NOTIMPL; }
    STDMETHODIMP OnOverwrite(IFileDialog*, IShellItem*, FDE_OVERWRITE_RESPONSE*) noexcept override { return E_NOTIMPL; }

    juce::File selected;
};

const char* jsonResponse(Session* session, juce::Array<juce::var> values)
{
    session->response = juce::JSON::toString(juce::var(std::move(values)), true);
    return session->response.toRawUTF8();
}

extern "C" __declspec(dllexport) const char* ma_audio_waveform(
    Session* session, const wchar_t* path, std::uint32_t sampleRate, std::uint64_t frames) noexcept
{
    try
    {
        const juce::File file{juce::String(path)};
        if (!file.existsAsFile() || sampleRate == 0 || frames == 0)
            return nullptr;

        constexpr std::uint64_t resolution = 64;
        constexpr std::uint64_t maxPeaks = 8192;
        const auto now = std::chrono::steady_clock::now();
        std::erase_if(session->waveformScans, [now](const auto& entry)
        {
            return now - entry.second.lastRead > std::chrono::seconds(6);
        });
        const auto key = std::wstring(path);
        auto& scan = session->waveformScans[key];
        scan.lastRead = now;
        if (!scan.thumbnail)
        {
            auto& engine = session->engine;
            auto thumbnail = engine.getUIBehaviour().createAudioThumbnail(static_cast<int>(resolution),
                engine.getAudioFileFormatManager().readFormatManager, engine.getAudioFileManager().getAudioThumbnailCache());
            scan.thumbnail = std::make_unique<te::SmartThumbnail>(engine, te::AudioFile(engine, file),
                session->waveformRepaintTarget, nullptr, std::move(thumbnail));
            return "null";
        }

        auto& thumbnail = *scan.thumbnail;
        if (thumbnail.isOutOfDate() || !thumbnail.isFullyLoaded())
            return "null";
        const auto channels = thumbnail.getNumChannels();
        if (channels == 0 || std::abs(thumbnail.getTotalLength() * sampleRate - double(frames)) > 0.5)
        {
            session->waveformScans.erase(key);
            return nullptr;
        }

        // shortcut: 长素材合并峰值以限制单次传输，局部放大需要更精细时改为按范围返回。
        const auto step = ((frames - 1) / (resolution * maxPeaks) + 1) * resolution;
        juce::Array<juce::var> peaks;
        peaks.ensureStorageAllocated(static_cast<int>((1 + (frames - 1) / step) * 2));
        for (std::uint64_t start = 0; start < frames; start += step)
        {
            // JUCE 的末桶索引包含端点，传入最后一桶开头以免读取相邻峰值。
            const auto last = ((std::min(start + step, frames) - 1) / resolution) * resolution;
            float low = 0.0f, high = 0.0f;
            for (int channel = 0; channel < channels; ++channel)
            {
                float minValue, maxValue;
                thumbnail.getApproximateMinMax((double(start) + 0.25) / sampleRate,
                    (double(last) + 0.25) / sampleRate, channel, minValue, maxValue);
                low = std::min(low, minValue);
                high = std::max(high, maxValue);
            }
            peaks.add(low);
            peaks.add(high);
        }
        auto response = std::make_unique<juce::DynamicObject>();
        response->setProperty("framesPerPeak", static_cast<juce::int64>(step));
        response->setProperty("peaks", juce::var(std::move(peaks)));
        session->response = juce::JSON::toString(juce::var(response.release()), true);
        session->waveformScans.erase(key);
        return session->response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_choose_vst3(Session* session) noexcept
{
    try
    {
        ComApartment apartment;
        if (FAILED(apartment.result))
            return nullptr;
        const COMDLG_FILTERSPEC vst3{L"VST3 插件", L"*.vst3"};
        const auto dialog = openFileDialog(L"选择 VST3 插件", vst3);
        if (!dialog)
            return nullptr;

        juce::VST3PluginFormat format;
        const auto folders = format.getDefaultLocationsToSearch();
        if (folders.getNumPaths() > 0)
        {
            ComPtr<IShellItem> base;
            if (SUCCEEDED(SHCreateItemFromParsingName(folders[0].getFullPathName().toWideCharPointer(),
                                                     nullptr, IID_PPV_ARGS(base.GetAddressOf()))))
                dialog->SetDefaultFolder(base.Get());
        }

        auto choice = Microsoft::WRL::Make<Vst3Choice>();
        DWORD cookie = 0;
        if (!choice || FAILED(dialog->Advise(choice.Get(), &cookie)))
            return nullptr;
        const auto result = dialog->Show(GetActiveWindow());
        dialog->Unadvise(cookie);
        if (result == HRESULT_FROM_WIN32(ERROR_CANCELLED))
            return "";
        if (FAILED(result) || !choice->selected.exists())
            return nullptr;
        session->response = choice->selected.getFullPathName();
        return session->response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

static const char* chooseMedia(Session* session, int kind) noexcept
{
    try
    {
        ComApartment apartment;
        if (FAILED(apartment.result))
            return nullptr;
        const COMDLG_FILTERSPEC wav{L"WAV 音频", L"*.wav"};
        const COMDLG_FILTERSPEC midi{L"标准 MIDI", L"*.mid;*.midi"};
        const COMDLG_FILTERSPEC audio{L"参考音频", L"*.wav;*.mp3;*.flac;*.ogg;*.oga"};
        const COMDLG_FILTERSPEC sfz{L"SFZ 采样音色", L"*.sfz"};
        const COMDLG_FILTERSPEC video{L"视频", L"*.mp4;*.mov;*.m4v;*.mkv;*.webm"};
        const auto dialog = openFileDialog(kind == 5 ? L"定位参考视频源文件" : kind == 4 ? L"选择 SFZ 采样音色" : kind == 1 ? L"选择标准 MIDI" : L"选择参考音频",
                                           kind == 5 ? video : kind == 4 ? sfz : kind == 1 ? midi : kind == 2 ? audio : wav);
        if (dialog && kind == 3)
        {
            DWORD flags{};
            if (FAILED(dialog->GetOptions(&flags)) || FAILED(dialog->SetOptions((flags & ~FOS_FILEMUSTEXIST) | FOS_PICKFOLDERS)))
                return nullptr;
            dialog->SetTitle(L"选择上级目录");
        }
        if (!dialog)
            return nullptr;
        const auto result = dialog->Show(GetActiveWindow());
        if (result == HRESULT_FROM_WIN32(ERROR_CANCELLED))
            return "";
        ComPtr<IShellItem> item;
        if (FAILED(result) || FAILED(dialog->GetResult(item.GetAddressOf())))
            return nullptr;
        session->response = filesystemItem(item.Get()).getFullPathName();
        return session->response.isNotEmpty() ? session->response.toRawUTF8() : nullptr;
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_choose_wav(Session* session) noexcept { return chooseMedia(session, 0); }
extern "C" __declspec(dllexport) const char* ma_choose_midi(Session* session) noexcept { return chooseMedia(session, 1); }
extern "C" __declspec(dllexport) const char* ma_choose_audio(Session* session) noexcept { return chooseMedia(session, 2); }
extern "C" __declspec(dllexport) const char* ma_choose_stems_directory(Session* session) noexcept { return chooseMedia(session, 3); }
extern "C" __declspec(dllexport) const char* ma_choose_video(Session* session) noexcept { return chooseMedia(session, 5); }
extern "C" __declspec(dllexport) const char* ma_choose_sfz(Session* session) noexcept { return chooseMedia(session, 4); }

extern "C" __declspec(dllexport) std::uint32_t ma_render_warped_audio(
    const wchar_t* source, std::uint64_t offset, std::uint64_t frames,
    std::uint64_t cycle, std::uint64_t phase, const StretchPoint* points, std::size_t count, const VoiceMap* voice, const wchar_t* output,
    StretchCancelled cancelled, const void* token) noexcept
{
    try { return stretchWav(source, offset, frames, cycle, phase, points, count, voice, output, cancelled, token) ? 1 : 0; }
    catch (...) { return 0; }
}

bool renderWav(ProjectEdit& project, const juce::File& output, RenderOptions options)
{
    if (options.start >= options.end || !output.getParentDirectory().exists())
        return false;
    AudioRender render(project, output, options);
    float progress = 0.0f;
    std::uint32_t status;
    do { status = render.step(progress); } while (status == 2);
    return status == 1;
}
}

extern "C" __declspec(dllexport) const char* ma_vst3_paths() noexcept
{
    try
    {
        juce::VST3PluginFormat format;
        juce::Array<juce::var> paths;
        for (const auto& path : format.searchPathsForPlugins(format.getDefaultLocationsToSearch(), true, false))
            paths.add(path);
        static thread_local juce::String response;
        response = juce::JSON::toString(juce::var(std::move(paths)), true);
        return response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_probe_vst3(const wchar_t* file) noexcept
{
    try
    {
        juce::ScopedJuceInitialiser_GUI initialise;
        juce::VST3PluginFormat format;
        const juce::String path(file);
        juce::OwnedArray<juce::PluginDescription> descriptions;
        format.findAllTypesForFile(descriptions, path);
        juce::Array<juce::var> result;
        for (const auto* description : descriptions)
        {
            juce::DynamicObject::Ptr item(new juce::DynamicObject());
            item->setProperty("class_uid", description->vst3ClassUid);
            item->setProperty("vendor", description->manufacturerName);
            item->setProperty("version", description->version);
            item->setProperty("name", description->name);
            item->setProperty("path", path);
            item->setProperty("instrument", description->isInstrument);
            result.add(juce::var(item.get()));
        }
        static thread_local juce::String response;
        response = juce::JSON::toString(juce::var(std::move(result)), true);
        return response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_open_plugin_ui(
    Session* session, std::uint32_t trackId, std::uint32_t slotId) noexcept
{
    try
    {
        auto* slot = session->findSlot(trackId, slotId);
        if (!slot || !slot->instance())
            return 0;
        if (session->deviceReady())
            session->project->edit->getTransport().ensureContextAllocated();
        if (!slot->window)
            slot->window = std::make_unique<PluginWindow>(slot->plugin->getName());
        auto& window = *slot->window;
        if (!window.getContentComponent())
        {
            auto editor = slot->plugin->createEditor();
            if (!editor)
                return 0;
            window.setResizable(editor->allowWindowResizing(), false);
            window.setContentOwned(editor.release(), true);
            window.centreWithSize(window.getWidth(), window.getHeight());
        }
        window.setVisible(true);
        window.toFront(true);
        return window.getPeer() ? 1 : 0;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_close_plugin_ui(
    Session* session, std::uint32_t trackId, std::uint32_t slotId) noexcept
{
    try
    {
        if (auto* slot = session->findSlot(trackId, slotId))
        {
            slot->window.reset();
            return 1;
        }
    }
    catch (...) {}
    return 0;
}

extern "C" __declspec(dllexport) std::uint32_t ma_plugin_ui_is_open(
    Session* session, std::uint32_t trackId, std::uint32_t slotId) noexcept
{
    if (const auto* slot = session->findSlot(trackId, slotId))
        return slot->window && slot->window->isVisible() && slot->window->getContentComponent() ? 1 : 0;
    return 0;
}

// Surge 的 FXP 数据块即处理器状态。沿用 JUCE VST3 宿主的 IComponent 保存格式。
extern "C" __declspec(dllexport) const char* ma_surge_state(
    Session* session, const void* data, std::uint32_t length) noexcept
{
    try
    {
        juce::XmlElement state("VST3PluginState");
        state.createNewChildElement("IComponent")->addTextElement(juce::MemoryBlock(data, length).toBase64Encoding());
        juce::MemoryBlock bytes;
        juce::AudioProcessor::copyXmlToBinary(state, bytes);
        session->response = juce::Base64::toBase64(bytes.getData(), bytes.getSize());
        return session->response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_plugin_state(
    Session* session, std::uint32_t trackId, std::uint32_t slotId) noexcept
{
    try
    {
        auto* slot = session->findSlot(trackId, slotId);
        if (!slot)
            return nullptr;
        if (auto* instance = slot->instance())
        {
            juce::MemoryBlock bytes;
            instance->getStateInformation(bytes);
            session->response = juce::Base64::toBase64(bytes.getData(), bytes.getSize());
            return session->response.toRawUTF8();
        }
        return slot->plugin ? "" : nullptr;
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_plugin_info(
    Session* session, std::uint32_t trackId, std::uint32_t slotId) noexcept
{
    try
    {
        auto* slot = session->findSlot(trackId, slotId);
        auto* instance = slot ? slot->instance() : nullptr;
        juce::DynamicObject::Ptr info(new juce::DynamicObject());
        const auto ports = [&](bool input) {
            juce::Array<juce::var> items;
            for (int i = 0; instance && i < instance->getBusCount(input); ++i)
            {
                const auto* bus = instance->getBus(input, i);
                juce::DynamicObject::Ptr item(new juce::DynamicObject());
                item->setProperty("port", i);
                item->setProperty("name", bus->getName());
                item->setProperty("channels", bus->isEnabled() ? bus->getNumberOfChannels() : bus->getLastEnabledLayout().size());
                item->setProperty("enabled", bus->isEnabled());
                items.add(juce::var(item.get()));
            }
            return items;
        };
        info->setProperty("track", static_cast<juce::int64>(trackId));
        info->setProperty("slot", static_cast<juce::int64>(slotId));
        const auto* proxy=slot ? dynamic_cast<slot_bridge::Insert*>(slot->plugin.get()) : nullptr;
        info->setProperty("missing", !instance && !proxy);
        if (instance)
        {
            info->setProperty("name", instance->getName());
            const auto desc = instance->getPluginDescription();
            info->setProperty("classUid", desc.vst3ClassUid);
            info->setProperty("version", desc.version);
            info->setProperty("vendor", desc.manufacturerName);
        }
        juce::Array<juce::var> unavailable;
        if (slot)
            for (auto id : slot->unavailable)
                unavailable.add(static_cast<juce::int64>(id));
        info->setProperty("unavailableParameters", unavailable);
        info->setProperty("inputs", ports(true));
        info->setProperty("outputs", ports(false));
        info->setProperty("latencySamples", instance ? instance->getLatencySamples() : 0);
        if (proxy && proxy->link)
        {
            auto& link=*proxy->link;
            const auto& shared=*link.data;
            info->setProperty("latencySamples", static_cast<int>(link.fixedDelay));
            juce::DynamicObject::Ptr stats(new juce::DynamicObject());
            const auto set=[&](auto key, unsigned v){stats->setProperty(key,static_cast<juce::int64>(v));};
            stats->setProperty("instrument",link.slot==0);
            set("midi_sent",shared.midiSent.load());set("midi_lost",shared.midiLost.load());set("resets",shared.resets.load());
            set("mmcss",shared.mmcss.load());set("worker_ready",shared.ready.load());set("restart_ack",link.restarts.load());
            set("sample_rate",static_cast<unsigned>(shared.sampleRate));set("device_mismatch",link.deviceMismatch.load());
            set("sent",link.sent.load()); set("processed",shared.processed.load());
            set("parameter_ack",shared.applied.load()); set("parameter_rejected",shared.rejected.load());
            set("automation_lanes",shared.laneCount); set("automation_writes",shared.automated.load());
            set("input_channels",shared.inputChannels.load()); set("output_channels",shared.outputChannels.load());
            set("wet_frames",link.wetFrames.load()); set("wet_returns",link.returns.load());
            set("fade_frames",link.fadeFrames.load()); set("raw_return_step_ppm",link.rawStep.load());
            set("return_step_ppm",link.blendedStep.load());
            set("longest_dry",link.maxDry.load()); set("invalid_frames",link.nonFinite.load());
            set("epoch",link.epoch.load()); set("first_input",link.epochInput.load());
            const auto note=link.epochNote.load(), wet=link.epochWet.load();
            set("first_output",link.epochOutput.load()); set("first_wet",wet); set("first_note_on",note);
            if (note && wet>=note) set("note_to_wet_frames",wet-note);
            set("dry_frames",link.missed.load()); set("queue_full",link.dropped.load());
            set("late_blocks",link.late.load()); set("latency_changes",shared.changes.load());
            const auto latency=shared.latency.load();
            set("max_process_us",shared.maxProcessUs.load()); set("slot_latency",latency); set("total_latency",link.fixedDelay);
            stats->setProperty("latency_exceeded",!slot_bridge::fitsDelay(link.fixedDelay,latency,link.callbackFrames.load()));
            info->setProperty("isolation",juce::var(stats.get()));
        }
        const auto tail = instance ? instance->getTailLengthSeconds() : 0.0;
        info->setProperty("tailSeconds", std::isfinite(tail) ? tail : -1.0);
        session->response = juce::JSON::toString(juce::var(info.get()), true);
        return session->response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}

// 旧工程没有原生参数 ID，只在迁移时读取该 class 的原始列表顺序。
extern "C" __declspec(dllexport) const char* ma_vst3_parameter_ids(const wchar_t* file, const wchar_t* classUid) noexcept
{
    try
    {
        juce::VST3PluginFormat format;
        juce::OwnedArray<juce::PluginDescription> descriptions;
        format.findAllTypesForFile(descriptions, juce::String(file));
        for (const auto* description : descriptions)
        {
            if (description->vst3ClassUid != juce::String(classUid))
                continue;
            juce::String error;
            auto plugin = format.createInstanceFromDescription(*description, 44100, 512, error);
            if (!plugin)
                return nullptr;
            juce::Array<juce::var> ids;
            for (auto* p : plugin->getParameters())
                ids.add(static_cast<juce::int64>(nativeId(*p)));
            static thread_local juce::String result;
            result = juce::JSON::toString(juce::var(ids), true);
            return result.toRawUTF8();
        }
    }
    catch (...) {}
    return nullptr;
}

static juce::Array<juce::var> pluginParameterValues(const PluginSlot& slot)
{
    juce::Array<juce::var> result;
    if (auto* instance = slot.instance())
    {
        const auto desc = instance->getPluginDescription();
        for (const auto* parameter : instance->getParameters())
        {
            juce::DynamicObject::Ptr item(new juce::DynamicObject());
            if (result.isEmpty())
            {
                item->setProperty("class_uid", desc.vst3ClassUid);
                item->setProperty("plugin_version", desc.version);
            }
            const auto value = parameter->getValue();
            item->setProperty("index", static_cast<juce::int64>(nativeId(*parameter)));
            const bool writable = juce::vst3ParameterWritable(*parameter);
            item->setProperty("writable", writable);
            item->setProperty("name", parameter->getName(128));
            item->setProperty("value", static_cast<double>(value));
            if (const auto* hosted = dynamic_cast<const juce::HostedAudioProcessorParameter*>(parameter))
                if (const auto id = hosted->getParameterID(); id.isNotEmpty())
                    item->setProperty("parameter_id", id);
            const auto unit = parameter->getLabel();
            if (unit.isNotEmpty())
                item->setProperty("unit", unit);
            item->setProperty("display", parameter->getText(value, 128));
            item->setProperty("start_display", parameter->getText(0.0f, 128));
            item->setProperty("end_display", parameter->getText(1.0f, 128));
            item->setProperty("default_value", static_cast<double>(parameter->getDefaultValue()));
            item->setProperty("automatable", writable && parameter->isAutomatable());
            if (parameter->isDiscrete())
            {
                const auto steps = parameter->getNumSteps();
                item->setProperty("steps", steps);
                if (steps >= 2 && steps <= 32)
                {
                    juce::Array<juce::var> labels;
                    for (int i = 0; i < steps; ++i)
                        labels.add(parameter->getText(static_cast<float>(i) / (steps - 1), 128));
                    item->setProperty("choices", labels);
                }
            }
            result.add(juce::var(item.get()));
        }
    }
    for (std::uint32_t index = 0; auto parameter = slot.nativeParameter(index); ++index)
    {
        juce::DynamicObject::Ptr item(new juce::DynamicObject());
        item->setProperty("writable", true);
        item->setProperty("index", static_cast<int>(index));
        item->setProperty("name", parameter->getParameterName());
        item->setProperty("parameter_id", parameter->paramID);
        item->setProperty("value", static_cast<double>(parameter->getCurrentNormalisedValue()));
        item->setProperty("display", parameter->getCurrentValueAsString());
        item->setProperty("start_display", parameter->valueToString(parameter->valueRange.start));
        item->setProperty("end_display", parameter->valueToString(parameter->valueRange.end));
        item->setProperty("automatable", true);
        if (auto* fx = dynamic_cast<StudioProcessor*>(slot.plugin.get()))
        {
            const auto& field = fx->fields[index];
            item->setProperty("unit", field.unit);
            item->setProperty("default_value", static_cast<double>(parameter->valueRange.convertTo0to1(field.initial)));
            if (field.toggle)
            {
                item->setProperty("steps", 2);
                item->setProperty("choices", juce::Array<juce::var>{"Off", "On"});
            }
        }
        if (slot.builtinEffect == BuiltinEffect::compressor)
        {
            constexpr const char* units[] = { "dB", "ratio", "ms", "ms", "dB", "dB" };
            if (index < std::size(units))
                item->setProperty("unit", units[index]);
        }
        if (slot.builtinEffect == BuiltinEffect::equaliser && index % 3 == 1)
            item->setProperty("unit", "dB");
        if (slot.builtinEffect == BuiltinEffect::dynamicEq && index < std::size(StudioDynamicEQ::units))
        {
            item->setProperty("unit", StudioDynamicEQ::units[index]);
            item->setProperty("default_value", static_cast<double>(parameter->valueRange.convertTo0to1(StudioDynamicEQ::defaults[index])));
        }
        if (slot.builtinEffect == BuiltinEffect::saturation)
            item->setProperty("unit", index == 0 ? "dB" : "%");
        if (slot.builtinEffect == BuiltinEffect::limiter)
            item->setProperty("unit", index == 0 ? "dBFS" : "ms");
        if (index == 0 && slot.builtinEffect == BuiltinEffect::delay)
        {
            item->setProperty("unit", "ms");
            item->setProperty("steps", 1000);
        }
        if ((slot.builtinEffect == BuiltinEffect::lowPass || slot.builtinEffect == BuiltinEffect::highPass)
            || (slot.builtinEffect == BuiltinEffect::equaliser && index % 3 == 0)
            || (slot.builtinEffect == BuiltinEffect::chorus && index == 0))
        {
            item->setProperty("unit", "Hz");
        }
        const auto& range = parameter->valueRange;
        if (!(slot.builtinEffect == BuiltinEffect::compressor && index < 2)
            && item->hasProperty("unit") && range.end > range.start
            && std::abs(range.convertFrom0to1(0.25f) - (range.start + range.getRange().getLength() * 0.25f)) < 0.001f
            && std::abs(range.convertFrom0to1(0.75f) - (range.start + range.getRange().getLength() * 0.75f)) < 0.001f)
        {
            item->setProperty("physical_min", static_cast<double>(range.start));
            item->setProperty("physical_max", static_cast<double>(range.end));
        }
        result.add(juce::var(item.get()));
    }
    return result;
}

extern "C" __declspec(dllexport) const char* ma_plugin_parameters(
    Session* session, std::uint32_t trackId, std::uint32_t slotId) noexcept
{
    try
    {
        if (auto* slot = session->findSlot(trackId, slotId); slot && slot->plugin)
            return jsonResponse(session, pluginParameterValues(*slot));
        return nullptr;
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_vst3_instrument_parameters(
    Session* session, const wchar_t* path, const wchar_t* classUid, const wchar_t* state) noexcept
{
    try
    {
        ProjectEdit scratch(session->engine, session->project->factory);
        PluginSlot slot;
        slot.plugin = createPlugin(*scratch.edit, scratch.factory, juce::String(path), true,
                                   BuiltinInstrument::synth, BuiltinEffect::none, slot.fallback, juce::String(classUid));
        if (!slot.instance() || (state && *state && !restorePluginState(slot, juce::String(state))))
            return nullptr;
        return jsonResponse(session, pluginParameterValues(slot));
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_vst3_effect_parameters(
    Session* session, const wchar_t* path, const wchar_t* classUid) noexcept
{
    try
    {
        // 候选槽可能尚未发布，单独实例化指定类，避免读取实时图中同编号槽。
        ProjectEdit scratch(session->engine, session->project->factory);
        PluginSlot slot;
        slot.plugin = createPlugin(*scratch.edit, scratch.factory, juce::String(path), false,
                                   BuiltinInstrument::synth, BuiltinEffect::none, slot.fallback, juce::String(classUid));
        return slot.instance() ? jsonResponse(session, pluginParameterValues(slot)) : nullptr;
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) const char* ma_builtin_effect_parameters(
    Session* session, BuiltinEffect effect) noexcept
{
    try
    {
        ProjectEdit scratch(session->engine, session->project->factory);
        PluginSlot slot;
        slot.builtinEffect = effect;
        slot.plugin = createPlugin(*scratch.edit, scratch.factory, {}, false, BuiltinInstrument::synth, effect, slot.fallback);
        return slot.plugin ? jsonResponse(session, pluginParameterValues(slot)) : nullptr;
    }
    catch (...) { return nullptr; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_set_plugin_parameter(Session* session,
    std::uint32_t trackId, std::uint32_t slotId, std::uint32_t index, float value) noexcept
{
    try
    {
        auto* track = trackId == 0 ? &session->project->master : session->findTrack(trackId);
        auto parameter = track ? track->parameter(slotId, index) : PluginParameter{};
        if (!parameter || !std::isfinite(value) || value < 0.0f || value > 1.0f)
            return 0;
        parameter.setValue(value);
        return 1;
    }
    catch (...) { return 0; }
}

static int renderDependencyError(const ProjectEdit& copy, const TrackView* values, size_t count,
                                 bool includeMaster, std::uint32_t* missing)
{
    // 允许抢救打开的空槽不能默默进入正式导出。检查本次离线实例，旁通主链时不检查主效果。
    const auto unavailable = [missing](const RuntimeTrack& runtime, std::uint32_t track)
    {
        const auto failure = [](const PluginSlot& slot) {
            if (!slot.path.endsWithIgnoreCase(".vst3")) return 0;
            if (slot.instance() == nullptr) return 3;
            return slot.unavailable.empty() ? 0 : 5;
        };
        missing[0] = track;
        missing[1] = 0;
        if (const auto error = failure(runtime.instrument))
            return error;
        for (const auto& [id, slot] : runtime.effects)
            if (const auto error = failure(slot))
            {
                missing[1] = id;
                return error;
            }
        return 0;
    };
    if (includeMaster)
        if (const auto error = unavailable(copy.master, 0))
            return error;
    for (const auto& value : std::span<const TrackView>(values, count))
    {
        const auto sends = std::span<const SendView>(value.sends, value.sendCount);
        if (!value.outputEnabled && !value.triggerEnabled
            && std::none_of(sends.begin(), sends.end(), [](const auto& s) { return s.enabled != 0; }))
            continue;
        if (auto it = copy.tracks.find(value.id); it != copy.tracks.end())
        {
            if (const auto error = unavailable(it->second, value.id))
                return error;
            if (it->second.instrument.fallback)
            {
                missing[0] = value.id;
                return 4;
            }
        }
    }
    return 0;
}

extern "C" __declspec(dllexport) std::uint32_t ma_render_window_spec(
    Session* session, const TrackView* values, size_t count, ProjectClock clock, const wchar_t* path,
    const RenderOptions* options) noexcept
{
    try
    {
        // 用独立 Edit 渲染工程快照，保留实时插件状态和播放位置。
        ProjectEdit copy(session->engine, session->project->factory);
        if (!options->includeMaster)
            clock.bypassMaster();
        if (!copy.replaceProject(values, count, clock))
            return 2;
        std::uint32_t missing[2]{};
        if (const auto error = renderDependencyError(copy, values, count, options->includeMaster, missing))
            return error;
        // Tracktion 只索引仍被引用的波表。让离线会话的连续渲染共用当前采样率的只读表。
        if (session->hosted && (!session->renderWaves || session->renderWaves->sampleRate != options->sampleRate)
            && std::ranges::any_of(copy.tracks, [](const auto& item) { return item.second.instrument.synthDefaults.has_value(); }))
            session->renderWaves = te::BandlimitedWaveLookupTables::getLookupTables(options->sampleRate);
        return renderWav(copy, juce::File(juce::String(path)), *options) ? 1 : 0;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_export_start_checked(
    Session* session, const TrackView* values, size_t count, ProjectClock clock, const wchar_t* path,
    RenderOptions* options, std::uint32_t* missing) noexcept
{
    try
    {
        const juce::File output{juce::String(path)};
        if (session->pendingExport || !output.getParentDirectory().exists())
            return 0;
        auto copy = std::make_unique<ProjectEdit>(session->engine, session->project->factory);
        if (options->includeMaster == 0)
            clock.bypassMaster();
        const auto ready = copy->replaceProject(values, count, clock);
        if (const auto error = renderDependencyError(*copy, values, count, options->includeMaster, missing))
            return error;
        if (!ready)
            return 2;
        session->pendingExport = std::make_unique<PendingExport>(std::move(copy), output, *options, std::span<const TrackView>(values, count));
        return 1;
    }
    catch (...) { return 0; }
}

extern "C" __declspec(dllexport) std::uint32_t ma_export_step(Session* session, float* progress) noexcept
{
    try
    {
        if (!session->pendingExport)
            return 0;
        const auto status = session->pendingExport->render.step(*progress);
        if (status != 2)
            session->pendingExport.reset();
        return status;
    }
    catch (...)
    {
        session->pendingExport.reset();
        return 0;
    }
}

extern "C" __declspec(dllexport) void ma_export_cancel(Session* session) noexcept
{
    session->pendingExport.reset();
}

extern "C" __declspec(dllexport) float ma_test_midi_block(Session* session, std::uint32_t status,
    std::uint32_t data1, std::uint32_t data2) noexcept
{
    if (!session->hosted || status > 0xef || data1 > 127 || data2 > 127)
        return 0.0f;
    juce::AudioBuffer<float> audio(testOutputs, testBlock);
    juce::MidiBuffer midi;
    audio.clear();
    if (status >= 0x80)
        midi.addEvent(juce::MidiMessage(static_cast<int>(status), static_cast<int>(data1), static_cast<int>(data2)), 0);
    session->engine.getDeviceManager().getHostedAudioDeviceInterface().processBlock(audio, midi);
    return audio.getRMSLevel(0, 0, testBlock);
}

static float hostedBlock(Session* session, std::uint64_t* elapsedNs, float* right, float* cue) noexcept
{
    if (!session->hosted)
        return 0.0f;
    juce::AudioBuffer<float> audio(testOutputs, testBlock);
    juce::MidiBuffer midi;
    audio.clear();
    if (cue || (session->recording && !session->recording->midiDevice))
    {
        const auto base = !session->recording || session->recording->testFrames < 96000 ? 750.0 : 1500.0;
        if (session->recording) session->recording->testFrames += testBlock;
        for (int channel = 0; channel < 4; ++channel)
            for (int frame = 0; frame < testBlock; ++frame)
                audio.setSample(channel, frame, 0.35f * std::sin(6.28318530718 * (base + channel * 375.0) * frame / 48000.0));
    }
    const auto begin = std::chrono::steady_clock::now();
    session->engine.getDeviceManager().getHostedAudioDeviceInterface().processBlock(audio, midi);
    *elapsedNs = static_cast<std::uint64_t>(std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - begin).count());
    *right = audio.getRMSLevel(1, 0, testBlock);
    if (cue)
    {
        for (int channel = 2; channel < testOutputs; ++channel)
            cue[channel - 2] = audio.getRMSLevel(channel, 0, testBlock);
    }
    return audio.getRMSLevel(0, 0, testBlock);
}

extern "C" __declspec(dllexport) float ma_hosted_block(Session* session, std::uint64_t* elapsedNs, float* right) noexcept
{
    return hostedBlock(session, elapsedNs, right, nullptr);
}

// 用已知帧位置的单脉冲测量虚拟回调内的软件返听，不含驱动及模数转换。
extern "C" __declspec(dllexport) int ma_test_cue_offset(Session* session) noexcept
{
    if (!session->hosted) return -1;
    juce::AudioBuffer<float> audio(testOutputs,testBlock);
    juce::MidiBuffer midi;
    audio.clear();
    constexpr int at=37;
    audio.setSample(0,at,0.5f);
    session->engine.getDeviceManager().getHostedAudioDeviceInterface().processBlock(audio,midi);
    for (int i=0;i<testBlock;++i)
        if (std::abs(audio.getSample(2,i))>0.0001f) return i-at;
    return -1;
}

extern "C" __declspec(dllexport) void ma_test_cue_block_v2(Session* session, float* levels) noexcept
{
    std::uint64_t ns{};
    levels[0] = hostedBlock(session, &ns, levels + 1, levels + 2);
}

#include "devices.inc"
