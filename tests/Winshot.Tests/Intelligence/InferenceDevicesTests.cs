namespace Winshot.Tests.Intelligence;

public sealed class InferenceDevicesTests
{
    private static readonly InferenceDevice Discrete = new("GeForce GT 730", 0, "10de:1287");
    private static readonly InferenceDevice Integrated = new("Intel UHD Graphics 630", 1, "8086:3e92");

    [Fact]
    public void AClearlyFasterGpuIsChosen()
    {
        Assert.Equal(Discrete, InferenceDevices.Fastest([(InferenceDevices.Cpu, 500), (Discrete, 120)]));
    }

    [Fact]
    public void AGpuBarelyFasterThanTheCpuIsNot()
    {
        Assert.Equal(InferenceDevices.Cpu, InferenceDevices.Fastest([(InferenceDevices.Cpu, 500), (Discrete, 470)]));
    }

    [Fact]
    public void AnIntegratedGpuCanBeatAnOldDiscreteOne()
    {
        Assert.Equal(Integrated, InferenceDevices.Fastest([(InferenceDevices.Cpu, 900), (Discrete, 700), (Integrated, 400)]));
    }

    [Fact]
    public void WithoutAWorkingGpuModelsStayOnTheCpu()
    {
        Assert.Equal(InferenceDevices.Cpu, InferenceDevices.Fastest([(InferenceDevices.Cpu, 500)]));
        Assert.Equal(InferenceDevices.Cpu, InferenceDevices.Fastest([]));
    }

    [Fact]
    public void AGpuIsUsedWhenTheCpuCouldNotBeTimed()
    {
        Assert.Equal(Discrete, InferenceDevices.Fastest([(Discrete, 300)]));
    }

    [Fact]
    public void TimingsReadAsDeviceAndMilliseconds()
    {
        Assert.Equal("CPU 512 ms, GeForce GT 730 1204 ms",
            InferenceDevices.Describe([(InferenceDevices.Cpu, 511.6), (Discrete, 1204.2)]));
    }
}
