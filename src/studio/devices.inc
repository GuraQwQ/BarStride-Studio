// 仅通过工作台线程调用。物理设备映射与工程路由相互独立。
namespace
{
namespace audioDevices
{
using Setup = juce::AudioDeviceManager::AudioDeviceSetup;
using Object = juce::DynamicObject;

juce::Array<juce::var> indices(const juce::BigInteger& bits)
{
    juce::Array<juce::var> result;
    for (int i = bits.findNextSetBit(0); i >= 0; i = bits.findNextSetBit(i + 1))
        result.add(i);
    return result;
}

bool readChannels(const juce::var& values, int limit, juce::BigInteger& channels, int maximum = 2)
{
    if (!values.isArray() || values.size() > maximum)
        return false;
    int previous = -1;
    for (const auto& value : *values.getArray())
    {
        const auto index = static_cast<juce::int64>(value);
        if (index <= previous || index >= limit)
            return false;
        previous = static_cast<int>(index);
        channels.setBit(previous);
    }
    return true;
}

juce::var capabilities(juce::AudioIODevice* device)
{
    Object::Ptr fields = new Object;
    juce::Array<juce::var> rates, sizes;
    juce::StringArray inputs, outputs;
    if (device)
    {
        inputs = device->getInputChannelNames();
        outputs = device->getOutputChannelNames();
        for (const auto value : device->getAvailableSampleRates())
            if (value > 0)
                rates.add(juce::roundToInt(value));
        for (const auto value : device->getAvailableBufferSizes())
            if (value > 0)
                sizes.add(value);
    }
    fields->setProperty("input_names", inputs);
    fields->setProperty("output_names", outputs);
    fields->setProperty("sample_rates", rates);
    fields->setProperty("buffer_sizes", sizes);
    return juce::var(fields.get());
}

juce::String route(te::DeviceManager& devices, const Setup& setup)
{
    // JUCE 将选中的物理通道按索引压紧，Tracktion 的逻辑起点始终是第一个回调通道。
    const bool input = !setup.inputChannels.isZero();
    devices.setDeviceOutChannelStereo(0, setup.outputChannels.countNumberOfSetBits() == 2);
    devices.setDeviceInChannelStereo(0, setup.inputChannels.countNumberOfSetBits() == 2);
    devices.rescanWaveDeviceList();
    devices.dispatchPendingUpdates();
    if (devices.getNumWaveOutDevices() == 0 || (input && devices.getNumWaveInDevices() == 0))
        return juce::String::fromUTF8("无法建立通道映射");
    devices.getWaveOutDevice(0)->setEnabled(true);
    devices.dispatchPendingUpdates();
    devices.setDefaultWaveOutDevice(devices.getWaveOutDevice(0)->getDeviceID());
    if (input)
    {
        devices.getWaveInDevice(0)->setEnabled(true);
        devices.dispatchPendingUpdates();
        devices.setDefaultWaveInDevice(devices.getWaveInDevice(0)->getDeviceID());
    }
    devices.dispatchPendingUpdates();
    if (devices.getDefaultWaveOutDevice() != devices.getWaveOutDevice(0)
        || (input && devices.getDefaultWaveInDevice() != devices.getWaveInDevice(0)))
        return juce::String::fromUTF8("默认音频通道未生效");
    return {};
}

juce::String open(te::DeviceManager& devices, const juce::String& driver, const Setup& setup)
{
    auto& manager = devices.deviceManager;
    manager.setCurrentAudioDeviceType(driver, false);
    if (const auto error = manager.setAudioDeviceSetup(setup, false); error.isNotEmpty())
        return error;
    auto* device = manager.getCurrentAudioDevice();
    if (!device || !device->isOpen())
        return juce::String::fromUTF8("音频设备未打开");
    const auto actual = manager.getAudioDeviceSetup();
    if (manager.getCurrentAudioDeviceType() != driver || actual.outputDeviceName != setup.outputDeviceName
        || (!setup.inputChannels.isZero() && actual.inputDeviceName != setup.inputDeviceName)
        || device->getActiveInputChannels() != setup.inputChannels
        || device->getActiveOutputChannels() != setup.outputChannels
        || (setup.sampleRate > 0 && device->getCurrentSampleRate() != setup.sampleRate)
        || (setup.bufferSize > 0 && device->getCurrentBufferSizeSamples() != setup.bufferSize))
        return juce::String::fromUTF8("实际采样率、缓冲或通道与所选配置不符");
    return route(devices, actual);
}

juce::String select(Session& session, juce::AudioIODeviceType* type,
                    const juce::var& config, unsigned operation, juce::var& limits)
{
    auto& devices = session.engine.getDeviceManager();
    auto& manager = devices.deviceManager;
    if (session.hosted)
        return juce::String::fromUTF8("测试设备不支持硬件配置");
    if (operation && (session.recording || session.pendingExport || session.project->edit->getTransport().isPlaying()))
        return juce::String::fromUTF8("请先停止播放、录音和导出");
    if (!config.isObject() && operation == 2)
    {
        manager.closeAudioDevice();
        session.hasDeviceConfig = false;
        return {};
    }
    if (!type)
        return juce::String::fromUTF8("找不到指定的音频驱动");
    Setup setup;
    setup.inputDeviceName = config["input"].toString();
    setup.outputDeviceName = config["output"].toString();
    setup.useDefaultInputChannels = setup.useDefaultOutputChannels = false;
    const auto driver = type->getTypeName();
    if (!type->getDeviceNames(false).contains(setup.outputDeviceName)
        || (setup.inputDeviceName.isNotEmpty() && !type->getDeviceNames(true).contains(setup.inputDeviceName)))
        return juce::String::fromUTF8("所选输入或输出设备已不可用");
    if (!type->hasSeparateInputsAndOutputs() && setup.inputDeviceName.isNotEmpty()
        && setup.inputDeviceName != setup.outputDeviceName)
        return juce::String::fromUTF8("该驱动需共用输入输出设备");
    const auto previous = manager.getAudioDeviceSetup();
    const auto previousDriver = manager.getCurrentAudioDeviceType();
    const auto wasOpen = session.deviceReady();
    {
        std::unique_ptr<juce::AudioIODevice> probe;
        auto* device = manager.getCurrentAudioDevice();
        if (!wasOpen || driver != previousDriver || setup.inputDeviceName != previous.inputDeviceName
            || setup.outputDeviceName != previous.outputDeviceName)
        {
            probe.reset(type->createDevice(setup.outputDeviceName, setup.inputDeviceName));
            device = probe.get();
        }
        if (!device)
            return juce::String::fromUTF8("无法读取所选设备能力");
        limits = capabilities(device);
        if (!operation)
            return {};
        if (!readChannels(config["input_channels"], device->getInputChannelNames().size(), setup.inputChannels, 32)
            || !readChannels(config["output_channels"], device->getOutputChannelNames().size(), setup.outputChannels)
            || setup.outputChannels.isZero() || (setup.inputDeviceName.isEmpty() != setup.inputChannels.isZero()))
            return juce::String::fromUTF8("输入支持 1–32 个通道，输出支持 1–2 个通道，请按升序选择");
        setup.sampleRate = static_cast<double>(config["sample_rate"]);
        setup.bufferSize = static_cast<int>(config["buffer_size"]);
        if ((setup.sampleRate && !device->getAvailableSampleRates().contains(setup.sampleRate)
                && setup.sampleRate != device->getCurrentSampleRate())
            || (setup.bufferSize && !device->getAvailableBufferSizes().contains(setup.bufferSize)
                && setup.bufferSize != device->getCurrentBufferSizeSamples()))
            return juce::String::fromUTF8("设备不支持所选采样率或缓冲大小");
    }
    session.stopInstrumentPreview();
    session.clearLiveNotes();
    juce::String error;
    try { error = open(devices, driver, setup); }
    catch (...) { error = juce::String::fromUTF8("音频驱动切换异常"); }
    if (error.isEmpty())
        session.hasDeviceConfig = operation == 1;
    else if (wasOpen)
    {
        if (const auto restored = open(devices, previousDriver, previous); restored.isNotEmpty())
            error += juce::String::fromUTF8("；原设备恢复失败：") + restored;
    }
    else
        manager.closeAudioDevice();
    return error;
}
}
}

extern "C" __declspec(dllexport) const char* ma_audio_devices(Session* session, const char* request,
                                                              std::uint32_t operation) noexcept
{
    try
    {
        auto& manager = session->engine.getDeviceManager().deviceManager;
        const auto config = juce::JSON::parse(juce::String::fromUTF8(request));
        juce::Array<juce::var> drivers;
        juce::AudioIODeviceType* requested = nullptr;
        for (auto* type : manager.getAvailableDeviceTypes())
        {
            if (!session->hosted)
                type->scanForDevices();
            juce::DynamicObject::Ptr item = new juce::DynamicObject;
            item->setProperty("name", type->getTypeName());
            item->setProperty("inputs", type->getDeviceNames(true));
            item->setProperty("outputs", type->getDeviceNames(false));
            item->setProperty("separate", type->hasSeparateInputsAndOutputs());
            drivers.add(juce::var(item.get()));
            if (config.isObject() && type->getTypeName() == config["driver"].toString())
                requested = type;
        }
        juce::var limits;
        juce::String error;
        if (config.isObject() || operation)
            error = audioDevices::select(*session, requested, config, operation, limits);
        auto* device = session->deviceReady() ? manager.getCurrentAudioDevice() : nullptr;
        juce::DynamicObject::Ptr report = new juce::DynamicObject;
        report->setProperty("drivers", drivers);
        report->setProperty("hosted", session->hosted);
        report->setProperty("xruns", device && !session->hosted ? device->getXRunCount() : -1);
        report->setProperty("last_xruns", session->lastXruns);
        report->setProperty("last_overloads", session->lastOverloads);
        report->setProperty("error", error);
        report->setProperty("capabilities", !operation && limits.isObject() ? limits : audioDevices::capabilities(device));
        report->setProperty("input_latency", device ? std::max(0, device->getInputLatencyInSamples()) : 0);
        report->setProperty("output_latency", device ? std::max(0, device->getOutputLatencyInSamples()) : 0);
        if (device)
        {
            const auto setup = manager.getAudioDeviceSetup();
            juce::DynamicObject::Ptr active = new juce::DynamicObject;
            active->setProperty("driver", manager.getCurrentAudioDeviceType());
            active->setProperty("input", device->getActiveInputChannels().isZero() ? juce::String() : setup.inputDeviceName);
            active->setProperty("output", setup.outputDeviceName);
            active->setProperty("input_channels", audioDevices::indices(device->getActiveInputChannels()));
            active->setProperty("output_channels", audioDevices::indices(device->getActiveOutputChannels()));
            active->setProperty("sample_rate", juce::roundToInt(device->getCurrentSampleRate()));
            active->setProperty("buffer_size", device->getCurrentBufferSizeSamples());
            report->setProperty("active", juce::var(active.get()));
        }
        session->response = juce::JSON::toString(juce::var(report.get()), true);
        return session->response.toRawUTF8();
    }
    catch (...) { return nullptr; }
}
