// 虚拟走带的双声道插入槽。音频线程不等待插件，错过播放时刻的效果块改用等延迟干声。
namespace slot_bridge
{
static_assert(std::atomic<unsigned>::is_always_lock_free);
constexpr unsigned capacity = 16, history = 32768;
struct Block
{
    std::atomic<unsigned> state{0}; // 0 可写，1 交给插件，2 处理完成
    uint64_t start{};
    unsigned length{}, epoch{}, latency{}, warmup{};
    float audio[2][testBlock]{};
};

struct Shared
{
    std::atomic<unsigned> ready{0}, delay{0}, latency{0}, changes{0}, processed{0}, maxProcessUs{0};
    Block blocks[capacity];
};

struct Link
{
    juce::String key;
    HANDLE mapping{}, event{};
    Shared* data{};
    unsigned track{}, slot{}, fixedDelay{};
    std::atomic<unsigned> epoch{1}, restarts{0}, sent{0}, missed{0}, dropped{0}, late{0};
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
    unsigned next{}, generation{}, worker{};
    uint64_t clock{}, wetFrom{};
public:
    std::shared_ptr<Link> link;
    static inline const juce::String xmlTypeName = "barstride_isolated_insert";
    explicit Insert(te::PluginCreationInfo info) : Plugin(info) {}
    ~Insert() override {notifyListenersOfDeletion();}
    juce::String getName() const override {return "Isolated VST3";}
    juce::String getSelectableDescription() override {return getName();}
    juce::String getPluginType() override {return xmlTypeName;}
    int getNumOutputChannelsGivenInputs(int) override {return 2;}
    double getLatencySeconds() override {return link ? link->fixedDelay / 48000.0 : 0.0;}
    void initialise(const te::PluginInitialisationInfo&) override {reset();}
    void deinitialise() override {}
    void reset() override {if (link) ++link->epoch;}
    void applyToBuffer(const te::PluginRenderContext& ctx) override
    {
        auto* buffer = ctx.destBuffer;
        if (!link || !buffer || buffer->getNumChannels()<1) return;
        auto& pipe = *link->data;
        const auto epoch = link->epoch.load();
        const auto delay = link->fixedDelay;
        if (epoch != generation) {generation = epoch; clock = 0; wetFrom=0;}
        if (const auto n=link->restarts.load(); n!=worker){worker=n;next=0;wetFrom=clock+delay;}
        const bool loading=worker && !pipe.ready.load();
        for (auto& b : pipe.blocks)
        {
            if (b.state.load(std::memory_order_acquire) != 2) continue;
            const unsigned count=b.length, latency=b.latency, skip=b.warmup;
            const auto start=b.start;
            if (b.epoch == epoch && latency <= delay-testBlock && count <= testBlock && start <= clock && skip < count)
            {
                const uint64_t time = start + delay - latency;
                if (time+skip < clock) ++link->late;
                for (unsigned j=skip; j<count; ++j)
                {
                    const auto at = time+j;
                    const float left=b.audio[0][j], right=b.audio[1][j];
                    if (at >= clock && at-clock < history && std::isfinite(left) && std::isfinite(right))
                        wet[at%history] = {at,epoch,left,right};
                }
            }
            b.state.store(0,std::memory_order_release);
        }
        auto* l = buffer->getWritePointer(0,ctx.bufferStartSample);
        auto* r = buffer->getNumChannels()>1 ? buffer->getWritePointer(1,ctx.bufferStartSample) : nullptr;
        for (int pos=0; pos<ctx.bufferNumSamples;)
        {
            auto& block = pipe.blocks[next%capacity];
            const bool free = !loading && block.state.load(std::memory_order_acquire)==0;
            const int size=std::min(testBlock,ctx.bufferNumSamples-pos);
            if (free) {block.start=clock;block.epoch=epoch;block.length=static_cast<unsigned>(size);}
            for (int j=0;j<size;++j,++clock,++pos)
            {
                const auto a=l[pos], b=r?r[pos]:a;
                if (free) {block.audio[0][j]=a;block.audio[1][j]=b;}
                const auto play=clock+delay;
                dry[play%history]={play,epoch,a,b};
                const auto& sample=wet[clock%history];
                const auto& fallback=dry[clock%history];
                const bool available=clock>=wetFrom && sample.epoch==epoch && sample.at==clock;
                const bool original=fallback.epoch==epoch && fallback.at==clock;
                if (!available && original) ++link->missed;
                l[pos]=available?sample.left:original?fallback.left:0.f;
                if (r) r[pos]=available?sample.right:original?fallback.right:0.f;
            }
            if (!free) {if (!loading) ++link->dropped;continue;}
            ++next;
            ++link->sent;
            block.state.store(1,std::memory_order_release);
            SetEvent(link->event);
        }
    }
};
}
