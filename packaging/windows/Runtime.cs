// 安装器独立于版本内的 Node 和音频引擎。只以校验通过的清单确定回收范围。
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Web.Script.Serialization;
using Microsoft.Win32;

class Runtime
{
    public class Entry { public string path { get; set; } public string sha256 { get; set; } }
    public class Inventory { public string version { get; set; } public Entry[] files { get; set; } }
    const string Manifest = "runtime-manifest.json", Desktop = "barstride-desktop.exe";
    const string Classes = @"Software\Classes\", ProgId = "BarstrideStudio.Project";
    const string Command = Classes + ProgId + @"\shell\open\command";
    const string NotificationApp = Classes + @"AppUserModelId\com.barstride.studio";
    static string root, versions, stage, shortcut, previous;
    static readonly JavaScriptSerializer json = new JavaScriptSerializer();
    static readonly StringComparer Names = StringComparer.OrdinalIgnoreCase;
    static readonly Regex Id = new Regex(@"\A\d+\.\d+\.\d+(?:-alpha\.\d+)?-[a-f0-9]{16}\z");
    static readonly List<string> log = new List<string>();

    static string Hash(Stream input)
    {
        using (var sha = SHA256.Create())
            return BitConverter.ToString(sha.ComputeHash(input)).Replace("-", "").ToLowerInvariant();
    }
    static string HashText(string text)
    {
        using (var s = new MemoryStream(Encoding.UTF8.GetBytes(text))) return Hash(s);
    }
    static void Plain(string path)
    {
        try {
            if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0)
                throw new InvalidDataException("拒绝链接路径 " + path);
        } catch (FileNotFoundException) {} catch (DirectoryNotFoundException) {}
    }
    static string FileIn(string folder, string name)
    {
        var path = folder;
        foreach (var part in name.Split('/')) {
            if (part.Length == 0 || part.EndsWith(".") || part.EndsWith(" ") ||
                part.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
                throw new InvalidDataException("清单路径无效");
            path = Path.Combine(path, part);
            Plain(path);
        }
        return path;
    }
    static bool Matches(string path, string hash)
    {
        if (!File.Exists(path)) return false;
        using (var input = File.OpenRead(path)) return Hash(input) == hash;
    }
    static string Folder(string id)
    {
        if (!Id.IsMatch(id)) throw new InvalidDataException("无效版本标识");
        return FileIn(versions, id);
    }
    static Entry[] Read(string dir, string id)
    {
        var m = json.Deserialize<Inventory>(File.ReadAllText(FileIn(dir, Manifest)));
        if (m.version + "-" + HashText(json.Serialize(m.files)).Substring(0,16) != id ||
            !m.files.Any(f => f.path == Desktop) || !m.files.Any(f => f.path == "barstride.exe") ||
            m.files.Select(f => f.path).Distinct(Names).Count() != m.files.Length)
            throw new InvalidDataException("版本与清单不一致 " + id);
        return m.files;
    }
    static void Publish(string from, string to)
    {
        Plain(to);
        if (File.Exists(to)) File.Replace(from, to, null);
        else File.Move(from, to);
    }

    // 优先使用已经装好的同版本文件。增量缺件只从指定基线取，复制后再验哈希。
    static void Install(string id, string baseline, string old)
    {
        var payload = Path.Combine(stage, "payload");
        var target = Folder(id);
        var files = Read(payload, id);
        var repair = Directory.Exists(target);
        var changed = new List<string>();
        var reused = 0;
        if (repair && Directory.EnumerateFileSystemEntries(target).Any()) Read(target, id);
        foreach (var f in files) {
            var dest = FileIn(payload, f.path);
            if (repair && Matches(FileIn(target, f.path), f.sha256)) continue;
            if (!File.Exists(dest) && baseline != "-") {
                if (!Names.Equals(old, baseline)) throw new InvalidDataException("增量基线不匹配，请使用完整包");
                var src = FileIn(Folder(baseline), f.path);
                Directory.CreateDirectory(Path.GetDirectoryName(dest));
                File.Copy(src, dest);
                reused++;
            }
            if (!Matches(dest, f.sha256)) throw new InvalidDataException("文件校验失败 " + f.path);
            changed.Add(f.path);
        }
        log.Add("目标 " + id + "，复用 " + reused + "，写入 " + changed.Count);
        if (!repair) Directory.Move(payload, target);
        else {
            if (changed.Count != 0) EnsureIdle(target);
            foreach (var name in changed) {
                var dest = FileIn(target, name);
                Directory.CreateDirectory(Path.GetDirectoryName(dest));
                Publish(FileIn(payload, name), dest);
            }
            Publish(FileIn(payload, Manifest), FileIn(target, Manifest));
        }
    }

    static dynamic Link(string path)
    {
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell"));
        return shell.CreateShortcut(path);
    }
    static string Current()
    {
        if (!File.Exists(shortcut)) return "";
        string exe = Link(shortcut).TargetPath;
        string id = Path.GetFileName(Path.GetDirectoryName(exe));
        if (!Names.Equals(exe, Path.Combine(Folder(id), Desktop)))
            throw new InvalidDataException("安装目录内已有其他快捷方式");
        return id;
    }
    static string Open(string id) { return "\"" + Path.Combine(Folder(id), Desktop) + "\" \"%1\""; }
    static void Register(string id)
    {
        var user = Registry.CurrentUser;
        using (var app = user.CreateSubKey(NotificationApp)) {
            app.SetValue("DisplayName", "BarStride Studio");
            app.SetValue("IconUri", Path.Combine(Folder(id), "project.ico"));
        }
        user.CreateSubKey(Classes + ProgId).SetValue("", "BarStride Studio 工程");
        user.CreateSubKey(Classes + ProgId + @"\DefaultIcon").SetValue("", "\"" + Path.Combine(Folder(id), "project.ico") + "\",0");
        user.CreateSubKey(Command).SetValue("", Open(id));
        user.CreateSubKey(Classes + @".bar\OpenWithProgids").SetValue(ProgId, "");
        if (Registry.GetValue(@"HKEY_CLASSES_ROOT\.bar", "", null) == null &&
            Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.bar\UserChoice", "ProgId", null) == null)
            user.CreateSubKey(Classes + ".bar").SetValue("", ProgId);
    }
    static void Activate(string id, string old)
    {
        var link = Path.Combine(stage, "BarStride Studio.lnk");
        dynamic l = Link(link);
        l.TargetPath = Path.Combine(Folder(id), Desktop);
        l.WorkingDirectory = Folder(id);
        l.Save();
        if (old != "" && old != id) {
            var next = Path.Combine(stage, "previous");
            File.WriteAllText(next, old);
            Publish(next, previous);
        }
        try {
            Register(id);
            Publish(link, shortcut);
        } catch {
            if (old != "") Register(old);
            throw;
        }
        log.Add("已启用 " + id);
    }
    static void Empty(string dir)
    {
        if (Directory.Exists(dir) && !Directory.EnumerateFileSystemEntries(dir).Any()) Directory.Delete(dir);
    }
    static void Verify(string id)
    {
        var dir = Folder(id);
        foreach (var f in Read(dir, id))
            if (!Matches(FileIn(dir, f.path), f.sha256))
                throw new InvalidDataException("版本校验失败 " + f.path);
    }
    static void EnsureIdle(string dir)
    {
        // Windows 已映射的程序文件可能仍允许打开，直到删除时才报占用。
        foreach (var name in new[] { "barstride", "barstride-desktop", "node" })
            foreach (var p in Process.GetProcessesByName(name)) using (p) {
                string exe;
                try { exe = p.MainModule.FileName; }
                catch (InvalidOperationException) { continue; }
                catch (System.ComponentModel.Win32Exception) { continue; }
                if (exe.StartsWith(dir + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                    throw new IOException("程序仍在运行");
            }
    }
    static void Collect(string keep, string backup)
    {
        foreach (var dir in Directory.GetDirectories(versions)) {
            var id = Path.GetFileName(dir);
            if (Names.Equals(id, keep) || Names.Equals(id, backup) || !Id.IsMatch(id)) continue;
            try {
                var files = Read(Folder(id), id);
                EnsureIdle(dir);
                var remove = new List<string>();
                var dirs = new HashSet<string>(Names);
                // 先检查整个版本是否被占用。保留未知文件与用户修改。
                foreach (var f in files) {
                    var path = FileIn(dir, f.path);
                    if (!File.Exists(path)) continue;
                    using (var s = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.None)) {
                        if (Hash(s) != f.sha256) continue;
                    }
                    remove.Add(path);
                    for (var parent = Path.GetDirectoryName(path); !Names.Equals(parent, dir); parent = Path.GetDirectoryName(parent))
                        dirs.Add(parent);
                }
                foreach (var file in remove) File.Delete(file);
                foreach (var d in dirs.OrderByDescending(p => p.Length)) Empty(d);
                File.Delete(Path.Combine(dir, Manifest));
                Empty(dir);
                log.Add("回收 " + id + "，移除 " + remove.Count + " 个文件");
            } catch (Exception e) { log.Add("跳过 " + id + "，" + e.Message); }
        }
    }

    static void Run(string mode, string id, string baseline)
    {
        Directory.CreateDirectory(versions);
        var old = Current();
        var backup = File.Exists(previous) ? File.ReadAllText(previous) : "";
        if (mode == "remove") {
            if (old != "") EnsureIdle(Folder(old));
            if (old != "" && (string)Registry.GetValue(@"HKEY_CURRENT_USER\" + Command, "", null) == Open(old)) {
                var u = Registry.CurrentUser;
                using (var app = u.OpenSubKey(NotificationApp, true)) {
                    if (app != null && (string)app.GetValue("IconUri") == Path.Combine(Folder(old), "project.ico")) {
                        app.DeleteValue("DisplayName", false);
                        app.DeleteValue("IconUri", false);
                    }
                }
                using (var ext = u.OpenSubKey(Classes + ".bar", true))
                    if (ext != null && (string)ext.GetValue("") == ProgId) ext.DeleteValue("");
                using (var list = u.OpenSubKey(Classes + @".bar\OpenWithProgids", true))
                    if (list != null) list.DeleteValue(ProgId, false);
                u.DeleteSubKeyTree(Classes + ProgId, false);
            }
            File.Delete(shortcut);
            File.Delete(previous);
            Collect("", "");
            Empty(versions);
            return;
        }
        if (mode == "clean") {
            if (old == "") throw new InvalidDataException("找不到当前版本");
            Verify(old);
            Collect(old, "");
            File.Delete(previous);
            return;
        }
        if (mode == "rollback") {
            id = backup;
            Verify(id);
        } else {
            Install(id, baseline, old);
            Publish(Path.Combine(stage, "Uninstall.exe"), FileIn(root, "Uninstall.exe"));
        }
        Activate(id, old);
        Collect(id, old != "" && old != id ? old : backup);
    }

    // 只接受与本次增量包一起构建的完整安装器。
    static int Fallback(string installer, string expected)
    {
        if (!File.Exists(installer)) return 3;
        using (var input = File.OpenRead(installer)) {
            if (Hash(input) != expected) return 3;
            using (var child = Process.Start(new ProcessStartInfo(installer, "/S /D=" + root) { UseShellExecute = false })) {
                child.WaitForExit();
                return child.ExitCode;
            }
        }
    }

    static int Main(string[] args)
    {
        stage = AppDomain.CurrentDomain.BaseDirectory.TrimEnd('\\');
        root = Path.GetDirectoryName(stage);
        try {
            versions = FileIn(root, "versions");
            shortcut = FileIn(root, "BarStride Studio.lnk");
            previous = FileIn(root, ".barstride-previous");
            using (var mutex = new Mutex(false, @"Local\Barstride-" + HashText(root.ToUpperInvariant()))) {
                try { if (!mutex.WaitOne(0)) throw new IOException("已有安装任务"); }
                catch (AbandonedMutexException) {}
                try { Run(args[0], args[1], args[2]); }
                finally { mutex.ReleaseMutex(); }
            }
            return 0;
        } catch (Exception e) {
            log.Add(e.Message);
            if (args.Length == 5 && args[0] == "install" && args[2] != "-") {
                log.Add("尝试同目录完整包");
                try {
                    int result = Fallback(args[3], args[4]);
                    log.Add(result == 0 ? "已由完整包修复" : "没有可用的匹配完整包或修复失败");
                    return result;
                }
                catch (Exception error) { log.Add(error.Message); }
            }
            return 2;
        } finally {
            try { File.WriteAllLines(FileIn(root, "barstride-install.log"), log); } catch {}
        }
    }
}
