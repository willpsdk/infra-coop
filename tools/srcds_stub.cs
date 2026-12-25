// srcds.exe for INFRA -- the twelve lines Loiste did not ship.
//
// INFRA has a complete dedicated server in bin/dedicated.dll: it exports
// DedicatedMain, it understands -game/-console/-port/+maxplayers/+map, and it
// carries VENGINE_HLDS_API_VERSION002.  The only missing piece is the stub
// executable every Source game puts next to the game binary, whose whole job
// is to load that DLL and call that one function.  Valve's is called
// srcds.exe; this is the same thing, built with the C# compiler that ships
// with Windows, because no C toolchain is needed for twelve lines.
//
// Build (x86 is not optional -- the engine is 32-bit):
//     csc /platform:x86 /out:srcds.exe tools/srcds_stub.cs
//
// It must sit in the game root, next to infra.exe: the engine works out where
// everything else lives from the path of the running executable.
//
//     srcds.exe -game infra -console +maxplayers 2 +map infra_ee_hallway
//
// Note on the patches: on a dedicated server the maxclients patch is not
// needed (the engine's single-player clamp is skipped when IsDedicated()),
// but phone-null becomes mandatory -- that helper returns NULL on the
// dedicated branch and then dereferences it.

using System;
using System.IO;
using System.Runtime.InteropServices;

static class Srcds
{
    const uint LOAD_WITH_ALTERED_SEARCH_PATH = 0x00000008;

    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Ansi)]
    static extern IntPtr LoadLibraryExA(string path, IntPtr reserved, uint flags);

    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Ansi)]
    static extern IntPtr GetProcAddress(IntPtr module, string name);

    [DllImport("kernel32", CharSet = CharSet.Ansi)]
    static extern IntPtr GetModuleHandleA(string name);

    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Ansi)]
    static extern bool SetDllDirectoryA(string path);

    [DllImport("kernel32", CharSet = CharSet.Ansi)]
    static extern IntPtr GetCommandLineA();

    // Plain `ret`, no immediate, at every exit of DedicatedMain: the caller
    // cleans the stack, so this is cdecl rather than the stdcall a WinMain-
    // shaped entry point would normally use.
    [UnmanagedFunctionPointer(CallingConvention.Cdecl, CharSet = CharSet.Ansi)]
    delegate int DedicatedMainFn(IntPtr instance, IntPtr prevInstance,
                                 string commandLine, int showCommand);

    static int Main(string[] args)
    {
        string root = AppDomain.CurrentDomain.BaseDirectory.TrimEnd(Path.DirectorySeparatorChar);
        string bin = Path.Combine(root, "bin");
        string dll = Path.Combine(bin, "dedicated.dll");

        if (!File.Exists(dll))
        {
            Console.Error.WriteLine("no dedicated.dll at " + dll);
            Console.Error.WriteLine("srcds.exe belongs in the game root, beside infra.exe.");
            return 1;
        }

        // dedicated.dll pulls in tier0, vstdlib and the rest by bare name.
        Directory.SetCurrentDirectory(root);
        SetDllDirectoryA(bin);

        IntPtr module = LoadLibraryExA(dll, IntPtr.Zero, LOAD_WITH_ALTERED_SEARCH_PATH);
        if (module == IntPtr.Zero)
        {
            Console.Error.WriteLine("could not load {0} (error {1})",
                                    dll, Marshal.GetLastWin32Error());
            return 2;
        }

        IntPtr entry = GetProcAddress(module, "DedicatedMain");
        if (entry == IntPtr.Zero)
        {
            Console.Error.WriteLine("dedicated.dll exports no DedicatedMain");
            return 3;
        }

        DedicatedMainFn dedicatedMain = (DedicatedMainFn)
            Marshal.GetDelegateForFunctionPointer(entry, typeof(DedicatedMainFn));

        // The whole command line, exe path and all -- not just the arguments.
        // The engine parses this itself and discards the first token as the
        // program name, so a string that begins with "-game" loses the -game:
        // the mod directory never gets a search path, and the first thing that
        // needs a file out of it dies with
        //     Unable to load manifest file 'scripts/game_sounds_manifest.txt'
        // even though the file is sitting right there.
        string commandLine = Marshal.PtrToStringAnsi(GetCommandLineA());
        return dedicatedMain(GetModuleHandleA(null), IntPtr.Zero, commandLine, 0);
    }
}
