namespace processing
{
using Frame = std::array<float, 2>;
using Spec = juce::dsp::ProcessSpec;

struct Field
{
    const char *id, *name, *unit;
    float low, high, initial;
    bool toggle = false;
};

float peak(Frame x) { return std::max(std::abs(x[0]), std::abs(x[1])); }
float gain(float db) { return juce::Decibels::decibelsToGain(db); }

struct Processor
{
    float rate = 48000;
    int latency = 0;
    static constexpr double tail = 0;
    void prepare(const Spec&) {}
    void reset() {}
    float timeCoeff(float ms) const { return 1 - std::exp(-1000.0f / (rate * ms)); }
    float cutoff(float hz) const
    {
        const auto g = std::tan(juce::MathConstants<float>::pi * std::min(0.45f, hz / rate));
        return g / (1 + g);
    }
};

struct LowPass
{
    Frame state{};
    Frame filter(Frame x, float g)
    {
        for (int c = 0; c < 2; ++c)
        {
            const auto delta = g * (x[c] - state[c]);
            x[c] = state[c] + delta;
            state[c] += 2 * delta;
        }
        return x;
    }
};

float overThreshold(float& envelope, float level, float threshold, float attack, float release)
{
    envelope += (level - envelope) * (level > envelope ? attack : release);
    return std::max(0.0f, juce::Decibels::gainToDecibels(envelope) - threshold);
}

struct Multiband : Processor
{
    static constexpr auto name = "Multiband Compressor";
    static constexpr Field fields[] = {
        {"low_freq", "Low Freq", "Hz", 60, 600, 180},
        {"high_freq", "High Freq", "Hz", 1000, 12000, 4000},
        {"low_threshold", "Low Threshold", "dBFS", -60, 0, -18},
        {"mid_threshold", "Mid Threshold", "dBFS", -60, 0, -18},
        {"high_threshold", "High Threshold", "dBFS", -60, 0, -18},
        {"low_ratio", "Low Ratio", "ratio", 1, 20, 2},
        {"mid_ratio", "Mid Ratio", "ratio", 1, 20, 2},
        {"high_ratio", "High Ratio", "ratio", 1, 20, 2},
        {"attack", "Attack", "ms", 0.1f, 100, 10},
        {"release", "Release", "ms", 10, 1000, 120},
        {"makeup", "Makeup", "dB", -12, 12, 0},
        {"mix", "Mix", "%", 0, 100, 100},
    };
    LowPass low, upper;
    std::array<float, 3> envelope{};
    void reset() { low = upper = {}; envelope = {}; }

    Frame process(Frame x, const float* p)
    {
        // 两个一阶互补分频点。仅叠加各段增益差，三段直通时与原信号逐样本相同。
        const auto l = low.filter(x, cutoff(p[0])), u = upper.filter(x, cutoff(p[1]));
        const Frame bands[] = {l, {u[0]-l[0], u[1]-l[1]}, {x[0]-u[0], x[1]-u[1]}};
        const float attack = timeCoeff(p[8]), release = timeCoeff(p[9]);
        Frame y = x;
        for (int b = 0; b < 3; ++b)
        {
            const auto over = overThreshold(envelope[b], peak(bands[b]), p[b+2], attack, release);
            const auto delta = gain(over * (1 / p[b+5] - 1)) - 1;
            for (int c = 0; c < 2; ++c) y[c] += bands[b][c] * delta;
        }
        const auto makeup = gain(p[10]);
        for (int c = 0; c < 2; ++c) y[c] = std::lerp(x[c], y[c] * makeup, p[11] * 0.01f);
        return y;
    }
};

struct DeEsser : Processor
{
    static constexpr auto name = "De-Esser";
    static constexpr Field fields[] = {
        {"frequency", "Frequency", "Hz", 2000, 12000, 6500},
        {"threshold", "Threshold", "dBFS", -60, 0, -24},
        {"reduction", "Reduction", "dB", 0, 24, 9},
        {"attack", "Attack", "ms", 0.1f, 20, 1},
        {"release", "Release", "ms", 10, 300, 65},
        {"listen", "Listen", "", 0, 1, 0, true},
    };
    LowPass split, detector;
    float envelope = 0;
    void reset() { split = detector = {}; envelope = 0; }

    Frame process(Frame x, const float* p)
    {
        const float g = cutoff(p[0]);
        const auto low = split.filter(x, g);
        const Frame high{x[0]-low[0], x[1]-low[1]};
        const auto residual = detector.filter(high, g);
        const Frame key{high[0]-residual[0], high[1]-residual[1]};
        const auto over = overThreshold(envelope, peak(key), p[1], timeCoeff(p[3]), timeCoeff(p[4]));
        const auto delta = gain(-std::min(over, p[2])) - 1;
        for (int c = 0; c < 2; ++c) x[c] = std::lerp(x[c] + high[c] * delta, key[c], p[5]);
        return x;
    }
};

struct Transient : Processor
{
    static constexpr auto name = "Transient Shaper";
    static constexpr Field fields[] = {
        {"attack", "Attack", "dB", -12, 12, 0},
        {"sustain", "Sustain", "dB", -12, 12, 0},
        {"speed", "Speed", "ms", 5, 100, 35},
        {"output", "Output", "dB", -12, 12, 0},
    };
    float fast = 0, slow = 0;
    void reset() { fast = slow = 0; }
    Frame process(Frame x, const float* p)
    {
        const float level = peak(x);
        fast += (level - fast) * timeCoeff(level > fast ? 0.5f : 5.0f);
        slow += (fast - slow) * timeCoeff(p[2]);
        const auto onset = std::max(0.0f, (fast - slow) / (fast + 0.0001f));
        const auto factor = gain(std::lerp(p[1], p[0], onset) + p[3]);
        return {x[0] * factor, x[1] * factor};
    }
};

struct Convolution : Processor
{
    static constexpr auto name = "Convolution";
    static constexpr Field fields[] = {
        {"space", "Space", "", 0, 2, 1},
        {"pre_delay", "Pre Delay", "ms", 0, 200, 15},
        {"damping", "Damping", "Hz", 1000, 20000, 9000},
        {"mix", "Mix", "%", 0, 100, 25},
    };
    using Engine = juce::dsp::Convolution;
    static constexpr Engine::NonUniform head{512};
    juce::dsp::ConvolutionMessageQueue queue{16};
    Engine engines[3]{{head, queue}, {head, queue}, {head, queue}};
    juce::AudioBuffer<float> wet[3];
    juce::dsp::DelayLine<float> delay;
    LowPass damping;
    int cursor = 0;
    static constexpr double tail = 2.01;

    // 固定 48 kHz 建模后交给 JUCE 重采样，保证换采样率仍用同一组反射。
    static juce::AudioBuffer<float> impulse(int space)
    {
        constexpr int lengths[] = {16800, 43200, 86400};
        constexpr float onset[] = {0.003f, 0.001f, 0.016f};
        const int length = lengths[space];
        juce::AudioBuffer<float> ir(2, length);
        ir.clear();
        for (int c = 0; c < 2; ++c)
        {
            juce::Random noise(7351 + 131 * space + c);
            auto* out = ir.getWritePointer(c);
            const int start = juce::roundToInt(48000 * onset[space]);
            const float decay = std::exp(-7.0f / (length - start));
            float energy = 0, level = 1;
            int reflection = start;
            for (int i = start; i < length; ++i)
            {
                // 房间的离散早反射、板式的密集扩散、大厅的缓慢扩散。
                const float t = (i - start) / 48000.0f;
                const float density = space == 1 ? 1.0f : std::min(1.0f, t * (space == 0 ? 80 : 16));
                float early = 0;
                if (space != 1 && i == reflection)
                {
                    early = noise.nextBool() ? 8.0f : -8.0f;
                    reflection += 97 + noise.nextInt(space == 0 ? 240 : 520);
                }
                out[i] = level * (density * (2 * noise.nextFloat() - 1) + early);
                energy += out[i] * out[i];
                level *= decay;
            }
            ir.applyGain(c, 0, length, 0.8f / std::sqrt(energy));
        }
        return ir;
    }
    void prepare(const Spec& spec)
    {
        delay.setMaximumDelayInSamples(static_cast<int>(std::ceil(rate * 0.2f)));
        delay.prepare(spec);
        for (int i = 0; i < 3; ++i)
        {
            wet[i].setSize(2, static_cast<int>(spec.maximumBlockSize));
            engines[i].loadImpulseResponse(impulse(i), 48000, Engine::Stereo::yes, Engine::Trim::no, Engine::Normalise::no);
            engines[i].prepare(spec);
        }
    }
    void reset()
    {
        for (auto& engine : engines) engine.reset();
        delay.reset();
        damping = {};
    }
    void convolve(const float* left, const float* right, int count)
    {
        cursor = 0;
        for (int i = 0; i < 3; ++i)
        {
            wet[i].copyFrom(0, 0, left, count);
            wet[i].copyFrom(1, 0, right, count);
            auto block = juce::dsp::AudioBlock<float>(wet[i]).getSubBlock(0, count);
            engines[i].process(juce::dsp::ProcessContextReplacing<float>(block));
        }
    }
    Frame process(Frame x, const float* p)
    {
        const int a = p[0] < 1 ? 0 : 1;
        Frame y;
        for (int c = 0; c < 2; ++c)
        {
            const float v = std::lerp(wet[a].getSample(c, cursor), wet[a+1].getSample(c, cursor), p[0] - a);
            delay.pushSample(c, v);
            y[c] = delay.popSample(c, p[1] * rate / 1000);
        }
        ++cursor;
        y = damping.filter(y, cutoff(p[2]));
        for (int c = 0; c < 2; ++c) y[c] = std::lerp(x[c], y[c], p[3] * 0.01f);
        return y;
    }
};

struct Stereo : Processor
{
    static constexpr auto name = "Stereo Imager";
    static constexpr Field fields[] = {
        {"width", "Width", "%", 0, 200, 100},
        {"mid_gain", "Mid Gain", "dB", -12, 12, 0},
        {"side_gain", "Side Gain", "dB", -12, 12, 0},
        {"balance", "Balance", "%", -100, 100, 0},
        {"bass_mono", "Bass Mono", "Hz", 0, 300, 0},
    };
    float bass = 0;
    void reset() { bass = 0; }
    Frame process(Frame x, const float* p)
    {
        const float mid = (x[0] + x[1]) * 0.5f * gain(p[1]);
        const float side = (x[0] - x[1]) * 0.5f;
        if (p[4] == 0) bass = 0;
        const float delta = cutoff(p[4]) * (side - bass);
        const float high = (side - bass - delta) * p[0] * 0.01f * gain(p[2]);
        bass += 2 * delta;
        return {(mid + high) * (1 - std::max(0.0f, p[3]) * 0.01f),
                (mid - high) * (1 + std::min(0.0f, p[3]) * 0.01f)};
    }
};

struct Phase : Processor
{
    static constexpr auto name = "Phase Align";
    static constexpr Field fields[] = {
        {"left_delay", "Left Delay", "ms", 0, 20, 0},
        {"right_delay", "Right Delay", "ms", 0, 20, 0},
        {"invert_left", "Invert Left", "", 0, 1, 0, true},
        {"invert_right", "Invert Right", "", 0, 1, 0, true},
    };
    static constexpr double tail = 0.02;
    juce::dsp::DelayLine<float> delay;
    void prepare(const Spec& spec)
    {
        delay.setMaximumDelayInSamples(static_cast<int>(std::ceil(rate * 0.02f)));
        delay.prepare(spec);
    }
    void reset() { delay.reset(); }
    Frame process(Frame x, const float* p)
    {
        for (int c = 0; c < 2; ++c)
        {
            delay.pushSample(c, x[c]);
            x[c] = delay.popSample(c, p[c] * rate / 1000) * (1 - 2 * p[c+2]);
        }
        return x;
    }
};

struct Mastering : Processor
{
    static constexpr auto name = "Mastering";
    static constexpr Field fields[] = {
        {"input", "Input", "dB", -18, 18, 0},
        {"threshold", "Threshold", "dBFS", -48, 0, -12},
        {"ratio", "Ratio", "ratio", 1, 10, 2},
        {"attack", "Attack", "ms", 0.1f, 100, 20},
        {"release", "Release", "ms", 10, 1000, 150},
        {"ceiling", "Ceiling", "dBFS", -12, 0, -1},
        {"output_release", "Output Release", "ms", 10, 500, 80},
    };
    struct Pair { Frame dry, compressed; };
    std::vector<Pair> ring;
    int cursor = 0;
    float envelope = 0, current = 0, previous = 0, limiter = 1;
    void prepare(const Spec&)
    {
        latency = std::max(1, juce::roundToInt(rate * 0.003f));
        ring.resize(latency);
    }
    void reset()
    {
        std::fill(ring.begin(), ring.end(), Pair{});
        cursor = 0;
        envelope = current = previous = 0;
        limiter = 1;
    }
    Frame process(Frame& dry, const float* p)
    {
        const float input = gain(p[0]);
        const auto over = overThreshold(envelope, peak(dry) * input, p[1], timeCoeff(p[3]), timeCoeff(p[4]));
        const auto scale = input * gain(over * (1 / p[2] - 1));
        const Frame compressed{dry[0] * scale, dry[1] * scale};
        const auto delayed = ring[cursor];
        ring[cursor] = {dry, compressed};
        dry = delayed.dry;

        // 相邻两窗覆盖整个前瞻区，避免峰值到达输出之前已经开始释放。
        current = std::max(current, peak(compressed));
        const float limit = gain(p[5]);
        const float target = limit / std::max({limit, previous, current});
        limiter += (target - limiter) * timeCoeff(target < limiter ? 0.3f : p[6]);
        if (++cursor == latency)
        {
            cursor = 0;
            previous = current;
            current = 0;
        }
        const auto y = delayed.compressed;
        const float factor = std::min(limiter, limit / std::max(limit, peak(y)));
        return {y[0] * factor, y[1] * factor};
    }
};
}
