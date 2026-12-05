using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;

public static class SvrMsixIdentity
{
    [ComImport, Guid("beb94909-e451-438b-b5a7-d79e767b75d8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface AppxFactory
    {
        void CreatePackageWriter(IStream stream, IntPtr settings, out IntPtr writer);
        void CreatePackageReader(IStream stream, out PackageReader reader);
    }

    [ComImport, Guid("b5c49650-99bc-481c-9a34-3d53a4106708"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface PackageReader
    {
        void GetBlockMap(out IntPtr blockMap);
        void GetFootprintFile(uint type, out IntPtr file);
        void GetPayloadFile([MarshalAs(UnmanagedType.LPWStr)] string name, out IntPtr file);
        void GetPayloadFiles(out IntPtr files);
        void GetManifest(out ManifestReader manifest);
    }

    [ComImport, Guid("4e1bd148-55a0-4480-a3d1-15544710637c"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface ManifestReader
    {
        void GetPackageId(out PackageId id);
    }

    [ComImport, Guid("283ce2d7-7153-4a91-9649-7a0f7240945f"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface PackageId
    {
        void GetName(out IntPtr name);
        void GetArchitecture(out uint architecture);
        void GetPublisher(out IntPtr publisher);
        void GetVersion(out ulong version);
        void GetResourceId(out IntPtr resourceId);
        void ComparePublisher([MarshalAs(UnmanagedType.LPWStr)] string publisher, out int same);
        void GetPackageFullName(out IntPtr name);
        void GetPackageFamilyName(out IntPtr name);
    }

    [DllImport("shlwapi.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int SHCreateStreamOnFileEx(string path, uint mode, uint attributes,
        [MarshalAs(UnmanagedType.Bool)] bool create, IStream template, out IStream stream);

    public static string ReadFamilyName(string path)
    {
        AppxFactory factory = null;
        IStream stream = null;
        PackageReader reader = null;
        ManifestReader manifest = null;
        PackageId identity = null;
        IntPtr result = IntPtr.Zero;
        try
        {
            factory = (AppxFactory)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("5842a140-ff9f-4166-8f5c-62f5b7b0c781")));
            // STGM_READ | STGM_SHARE_DENY_WRITE. The package is never registered or installed.
            Marshal.ThrowExceptionForHR(SHCreateStreamOnFileEx(path, 0x20, 0, false, null, out stream));
            factory.CreatePackageReader(stream, out reader);
            reader.GetManifest(out manifest);
            manifest.GetPackageId(out identity);
            identity.GetPackageFamilyName(out result);
            return Marshal.PtrToStringUni(result);
        }
        finally
        {
            Marshal.FreeCoTaskMem(result);
            foreach (object item in new object[] { identity, manifest, reader, stream, factory })
                if (item != null) Marshal.ReleaseComObject(item);
        }
    }
}
