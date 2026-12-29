// 双声道隔离槽。音频线程不等待插件，效果超时回退等延迟干声，乐器超时淡出到静音。
namespace slot_bridge
{
static_assert(std::atomic<unsigned>::is_always_lock_free);
// 容纳拆分后的设备回调，并给短时调度抖动留出排队空间。
constexpr unsigned capacity = 32, history = 32768;
constexpr unsigned maxEvents = 256;
constexpr unsigned maxLanes = 64;
// 预热后只设定一次补偿。小缓冲留四块，大缓冲留两个设备周期，最多沿用十二块。
constexpr unsigned delayFor(unsigned latency, unsigned callback)
{
    constexpr unsigned block = testBlock;
    const auto blocks = (callback + block - 1) / block;
    return ((latency + block - 1) / block + std::clamp(2 * blocks, 4u, 12u)) * block;
}
static_assert(delayFor(0, 128) == 1024 && delayFor(513, 256) == 1792 && delayFor(0, 2048) == 3072);
// 宿主每次设备回调只收一次回包，即使提交时拆成了多个 256 帧块。
constexpr bool fitsDelay(unsigned delay, unsigned latency, unsigned callback)
{
    return latency <= delay && delay - latency >= callback;
}
static_assert(fitsDelay(3072, 1024, 2048) && !fitsDelay(3072, 1025, 2048));
static_assert(std::is_trivially_copyable_v<juce::AudioPlayHead::PositionInfo>);
struct PlayHead final : juce::AudioPlayHead
{
    // 每个隔离进程仅有一个槽，播放头只在 processBlock 所在线程可用。
    inline static thread_local juce::Optional<PositionInfo> position;
    juce::Optional<PositionInfo> getPosition() const override { return position; }
};

struct ShortEvent { uint16_t offset; uint8_t size, bytes[3]; };
struct Block
{
    std::atomic<unsigned> state{0}; // 0 可写，1 交给插件，2 处理完成
    uint64_t start{};
    unsigned length{}, epoch{}, latency{}, warmup{};
    unsigned eventCount{};
    bool panic{};
    juce::AudioPlayHead::PositionInfo position;
    ShortEvent events[maxEvents]{};
    float automation[maxLanes]{};
    float audio[2][testBlock]{};
};

struct Shared
{
    double sampleRate{};
    bool instrument{};
    unsigned laneCount{}, laneIds[maxLanes]{};
    std::atomic<unsigned> automated{0}, inputChannels{0}, outputChannels{0};
    std::atomic<unsigned> midiSent{0}, midiLost{0}, resets{0};
    std::atomic<unsigned> mmcss{0}, ready{0}, latency{0}, changes{0}, processed{0}, maxProcessUs{0};
    std::atomic<unsigned> parameter{0}, value{0}, request{0}, applied{0}, rejected{0};
    Block blocks[capacity];
};

struct Link
{
    juce::String key;
    HANDLE mapping{}, event{};
    Shared* data{};
    unsigned track{}, slot{}, fixedDelay{}, next{};
    std::atomic<unsigned> callbackFrames{testBlock};
    std::atomic<unsigned> epoch{1}, restarts{0}, sent{0}, missed{0}, dropped{0}, late{0}, deviceMismatch{0};
    std::atomic<unsigned> wetFrames{0}, returns{0}, maxDry{0}, nonFinite{0};
    std::atomic<unsigned> fadeFrames{0}, rawStep{0}, blendedStep{0};
    std::atomic<unsigned> epochInput{0}, epochOutput{0}, epochWet{0}, epochNote{0};
    explicit Link(juce::String id) : key(std::move(id)) {}
    bool open(bool create)
    {
        const auto signal = key + "_notify";
        mapping = create ? CreateFileMappingW(INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, 0, sizeof(Shared), key.toWideCharPointer())
                         : OpenFileMappingW(FILE_MAP_WRITE, FALSE, key.toWideCharPointer());
        if (!mapping || (create && GetLastError() == ERROR_ALREADY_EXISTS)) return false;
        event = create ? CreateEventW(nullptr, FALSE, FALSE, signal.toWideCharPointer())
                       : OpenEventW(SYNCHRONIZE, FALSE, signal.toWideCharPointer());
        if (!event) return false;
        data = static_cast<Shared*>(MapViewOfFile(mapping, FILE_MAP_WRITE, 0, 0, sizeof(Shared)));
        if (data && create) new (data) Shared();
        return data != nullptr;
    }
    ~Link()
    {
        if (data) UnmapViewOfFile(data);
        if (event) CloseHandle(event);
        if (mapping) CloseHandle(mapping);
    }
};

class Insert final : public te::Plugin
{
    struct Frame {uint64_t at{}; unsigned epoch{}; float left{}, right{};};
    std::array<Frame,history> wet{}, dry{};
    unsigned generation{}, worker{}, dryRun{};
    tracktion::tempo::Sequence::Position beat{te::createPosition(edit.tempoSequence)};
    tracktion::tempo::Sequence::Position loopStart{te::createPosition(edit.tempoSequence)};
    tracktion::tempo::Sequence::Position loopEnd{te::createPosition(edit.tempoSequence)};
    unsigned fadeLength = 240;
    unsigned fadeLeft{}, toDry{};
    float tailL{}, tailR{};
    bool heardWet{};
    float lastL{}, lastR{};
    bool hadDry{};
    std::vector<te::AutomatableParameter*> lanes;
    uint64_t clock{}, wetFrom{};
public:
    std::shared_ptr<Link> link;
    static inline const juce::String xmlTypeName = "barstride_isolated_insert";
    explicit Insert(te::PluginCreationInfo info) : Plugin(info) {}
    bool attach(std::shared_ptr<Link> worker)
    {
        link = std::move(worker);
        const auto& pipe = *link->data;
        if (pipe.laneCount > maxLanes) return false;
        for (unsigned i = 0; i < pipe.laneCount; ++i)
        {
            const auto key = "vst3_" + juce::String(pipe.laneIds[i]);
            lanes.push_back(addParam(key, key, {0.f, 1.f}));
        }
        return true;
    }
    ~Insert() override {notifyListenersOfDeletion();}
    juce::String getName() const override {return "Isolated VST3";}
    juce::String getSelectableDescription() override {return getName();}
    juce::String getPluginType() override {return xmlTypeName;}
    bool isSynth() override { return link && link->slot==0; }
    bool takesMidiInput() override { return isSynth(); }
    bool producesAudioWhenNoAudioInput() override { return isSynth(); }
    bool noTail() override { return false; }
    void midiPanic() override { if (isSynth()) reset(); }
    int getNumOutputChannelsGivenInputs(int) override {return 2;}
    double getLatencySeconds() override {return link ? link->fixedDelay / link->data->sampleRate : 0.0;}
    void initialise(const te::PluginInitialisationInfo& info) override
    {
        fadeLength = std::max(1u, static_cast<unsigned>(info.sampleRate / 200.0));
        if (link)
        {
            link->deviceMismatch = info.sampleRate != link->data->sampleRate || info.blockSizeSamples > 8 * testBlock;
            link->callbackFrames = std::max(testBlock, info.blockSizeSamples);
        }
        reset();
    }
    void deinitialise() override {}
    void reset() override {if (link) ++link->epoch;}
    void applyToBuffer(const te::PluginRenderContext& ctx) override
    {
        auto* buffer = ctx.destBuffer;
        if (!link || !buffer || buffer->getNumChannels()<1 || ctx.bufferNumSamples<=0) return;
        auto& pipe = *link->data;
        const auto* midi = isSynth() ? ctx.bufferForMidiMessages : nullptr;
        if (midi && midi->isAllNotesOff) reset();
        int messageIndex = 0;
        const auto epoch = link->epoch.load();
        const auto delay = link->fixedDelay;
        if (epoch != generation)
        {
            generation = epoch; clock = 0; wetFrom = 0; dryRun = fadeLeft = toDry = 0; hadDry = heardWet = false;
            link->epochInput = link->epochOutput = link->epochWet = link->epochNote = 0;
        }
        if (const auto n=link->restarts.load(); n!=worker){worker=n;wetFrom=clock+delay;}
        auto callback=link->callbackFrames.load();
        if (static_cast<unsigned>(ctx.bufferNumSamples)>callback)
            link->callbackFrames=callback=static_cast<unsigned>(ctx.bufferNumSamples);
        const bool loading=!pipe.ready.load() || link->deviceMismatch.load();
        for (auto& b : pipe.blocks)
        {
            if (b.state.load(std::memory_order_acquire) != 2) continue;
            const unsigned count=b.length, latency=b.latency, skip=b.warmup;
            const auto start=b.start;
            if (b.epoch == epoch && fitsDelay(delay,latency,callback) && count <= testBlock && start <= clock && skip < count)
            {
                const uint64_t time = start + delay - latency;
                if (time+skip < clock) ++link->late;
                for (unsigned j=skip; j<count; ++j)
                {
                    const auto at = time+j;
                    const float left=b.audio[0][j], right=b.audio[1][j];
                    if (!std::isfinite(left) || !std::isfinite(right)) { ++link->nonFinite; continue; }
                    if (at >= clock && at-clock < history)
                        wet[at%history] = {at,epoch,left,right};
                }
            }
            b.state.store(0,std::memory_order_release);
        }
        auto* l = buffer->getWritePointer(0,ctx.bufferStartSample);
        auto* r = buffer->getNumChannels()>1 ? buffer->getWritePointer(1,ctx.bufferStartSample) : nullptr;
        juce::AudioPlayHead::PositionInfo position;
        auto& transport=edit.getTransport();
        position.setIsPlaying(ctx.isPlaying);
        position.setIsRecording(transport.isRecording());
        position.setIsLooping(transport.looping);
        if (position.getIsLooping())
        {
            const auto loop=transport.getLoopRange();
            loopStart.set(loop.getStart());
            loopEnd.set(loop.getEnd());
            position.setLoopPoints(juce::AudioPlayHead::LoopPoints{loopStart.getPPQTime(),loopEnd.getPPQTime()});
        }
        // PluginNode 已从 editTime 扣除整条链路的延迟，此处还原本槽输入块的工程时间。
        const auto origin=ctx.editTime.getStart()+tracktion::TimeDuration::fromSamples(delay,pipe.sampleRate);
        for (int pos=0; pos<ctx.bufferNumSamples;)
        {
            auto& block = pipe.blocks[link->next%capacity];
            const bool free = !loading && block.state.load(std::memory_order_acquire)==0;
            const int size=std::min(testBlock,ctx.bufferNumSamples-pos);
            if (free)
            {
                const auto time=origin+ctx.editTime.getLength()*(static_cast<double>(pos)/ctx.bufferNumSamples);
                beat.set(time);
                const auto meter=beat.getTimeSignature();
                position.setTimeInSeconds(time.inSeconds());
                position.setTimeInSamples(tracktion::toSamples(time,pipe.sampleRate));
                position.setBpm(beat.getTempo());
                position.setTimeSignature(juce::AudioPlayHead::TimeSignature{meter.numerator,meter.denominator});
                position.setPpqPosition(beat.getPPQTime());
                position.setPpqPositionOfLastBarStart(beat.getPPQTimeOfBarStart());
                block.position=position;
                block.start=clock;
                block.epoch=epoch;
                block.length=static_cast<unsigned>(size);
                block.eventCount=0;
                block.panic=false;
                // 宿主沿用 Tracktion 曲线与走带时钟。参数值随对应音频块入队，避免提前作用于积压块。
                for (size_t i = 0; i < lanes.size(); ++i)
                    block.automation[i] = lanes[i]->getCurrentValue();
            }
            for (;midi && messageIndex<midi->size();++messageIndex)
            {
                const auto& event=(*midi)[messageIndex];
                const int frame=std::clamp(juce::roundToInt(event.getTimeStamp()*pipe.sampleRate),0,ctx.bufferNumSamples-1);
                if (frame>=pos+size) break;
                const int bytes=event.getRawDataSize();
                if (!free || block.eventCount>=maxEvents || bytes<1 || bytes>3 || frame<pos)
                {
                    ++pipe.midiLost;
                    if (free) block.panic=true;
                    continue;
                }
                auto& out=block.events[block.eventCount++];
                out.offset=static_cast<uint16_t>(frame-pos);
                out.size=static_cast<uint8_t>(bytes);
                std::copy_n(event.getRawData(),bytes,out.bytes);
            }
            if (free && block.panic) { pipe.midiLost+=block.eventCount; block.eventCount=0; }
            if (free) pipe.midiSent+=block.eventCount;
            if (free && isSynth() && !link->epochNote.load())
                for (unsigned i=0; i<block.eventCount; ++i)
                {
                    const auto& e=block.events[i];
                    if (e.size==3 && (e.bytes[0]&0xf0)==0x90 && e.bytes[2])
                    {
                        link->epochNote=static_cast<unsigned>(clock+e.offset+1);
                        break;
                    }
                }
            unsigned used=0, missed=0, longest=dryRun, blended=0;
            auto input=link->epochInput.load(), output=link->epochOutput.load(), firstWet=link->epochWet.load();
            for (int j=0;j<size;++j,++clock,++pos)
            {
                const auto a=isSynth()?0.f:l[pos], b=!isSynth() && r?r[pos]:a;
                if (free) {block.audio[0][j]=a;block.audio[1][j]=b;}
                const auto play=clock+delay;
                dry[play%history]={play,epoch,a,b};
                const auto& sample=wet[clock%history];
                const auto& fallback=dry[clock%history];
                const bool available=clock>=wetFrom && sample.epoch==epoch && sample.at==clock;
                const bool original=fallback.epoch==epoch && fallback.at==clock;
                const bool returning = available && hadDry;
                if (available)
                {
                    ++used;
                    heardWet=true;
                    if (returning) {++link->returns; hadDry=false; fadeLeft=fadeLength;}
                    dryRun=0;
                }
                else if (original) {
                    if (!hadDry && heardWet) {tailL=lastL; tailR=lastR; toDry=fadeLength;}
                    ++missed; longest=std::max(longest,++dryRun); hadDry=true; fadeLeft=0;
                }
                // 用一基帧号记录本次定位后的首个信号。零表示尚未检测到。
                const auto index=static_cast<unsigned>(clock+1);
                if (!input && (std::abs(a)>0.0001f || std::abs(b)>0.0001f)) input=index;
                if (!firstWet && available && (std::abs(sample.left)>0.0001f || std::abs(sample.right)>0.0001f)) firstWet=index;
                l[pos]=available?sample.left:original?fallback.left:0.f;
                if (r) r[pos]=available?sample.right:original?fallback.right:0.f;
                // 失去下一块湿声时，沿用最后的输出值平滑衔接延迟对齐的干声，不额外排队。
                if (original && toDry)
                {
                    const float weight=static_cast<float>(fadeLength-toDry+1)/fadeLength;
                    l[pos]=std::lerp(tailL,fallback.left,weight);
                    if (r) r[pos]=std::lerp(tailR,fallback.right,weight);
                    --toDry;
                }
                if (available && original && fadeLeft)
                {
                    const float weight = static_cast<float>(fadeLength - fadeLeft + 1) / fadeLength;
                    l[pos]=std::lerp(toDry?l[pos]:fallback.left,sample.left,weight);
                    if (r) r[pos]=std::lerp(toDry?r[pos]:fallback.right,sample.right,weight);
                    --fadeLeft;
                    ++blended;
                    if (returning)
                    {
                        // 同一重入点比较硬切与实际输出的单帧跳变量，统计单位为满幅的百万分之一。
                        const auto step=[&](float left,float right) {
                            const float delta=std::max(std::abs(lastL-left),r ? std::abs(lastR-right) : 0.f);
                            return static_cast<unsigned>(std::min(delta,4000.f)*1000000.f);
                        };
                        link->rawStep=std::max(link->rawStep.load(),step(sample.left,sample.right));
                        link->blendedStep=std::max(link->blendedStep.load(),step(l[pos],r?r[pos]:0.f));
                    }
                }
                lastL=l[pos];
                lastR=r?r[pos]:0.f;
                if (!output && (std::abs(l[pos])>0.0001f || (r && std::abs(r[pos])>0.0001f))) output=index;
            }
            if (blended) link->fadeFrames+=blended;
            link->wetFrames+=used;
            link->missed+=missed;
            link->maxDry=std::max(link->maxDry.load(),longest);
            link->epochInput=input; link->epochOutput=output; link->epochWet=firstWet;
            if (!free) {if (!loading) ++link->dropped;continue;}
            ++link->next;
            ++link->sent;
            block.state.store(1,std::memory_order_release);
            SetEvent(link->event);
        }
    }
};
}
