// The GPU input is exactly one validated D3D12_DISPATCH_ARGUMENTS. Preserve
// even 3D grids without a product overflow or oversized NodeMaxDispatchGrid.
// Tile-list work (Y=Z=1) routes straight to the original shader.
struct DukkanArgs { uint3 dims; };
struct DukkanWork { uint grid : SV_DispatchGrid; uint2 yz; };
struct DukkanRows { uint grid : SV_DispatchGrid; uint width; uint z; };
struct DukkanSlices { uint grid : SV_DispatchGrid; uint2 xy; };

[Shader("node")]
[NodeLaunch("thread")]
[NodeIsProgramEntry]
void DukkanMain(ThreadNodeInputRecord<DukkanArgs> args,
                [MaxRecords(1)] NodeOutput<DukkanWork> DukkanKernel,
                [MaxRecords(1)] NodeOutput<DukkanSlices> DukkanPlanes)
{
    uint3 d = args.Get().dims;
    if (any(d == 0)) return;
    if (d.y == 1 && d.z == 1) {
        ThreadNodeOutputRecords<DukkanWork> work = DukkanKernel.GetThreadNodeOutputRecords(1);
        work.Get().grid = d.x;
        work.Get().yz = 0;
        work.OutputComplete();
    } else {
        ThreadNodeOutputRecords<DukkanSlices> slices = DukkanPlanes.GetThreadNodeOutputRecords(1);
        slices.Get().grid = d.z;
        slices.Get().xy = d.xy;
        slices.OutputComplete();
    }
}

[Shader("node")]
[NodeLaunch("broadcasting")]
[NodeMaxDispatchGrid(65535,1,1)]
[numthreads(1,1,1)]
void DukkanPlanes(DispatchNodeInputRecord<DukkanSlices> input,
                  [MaxRecords(1)] NodeOutput<DukkanRows> DukkanLines,
                  uint3 id : SV_GroupID)
{
    ThreadNodeOutputRecords<DukkanRows> row = DukkanLines.GetThreadNodeOutputRecords(1);
    row.Get().grid = input.Get().xy.y;
    row.Get().width = input.Get().xy.x;
    row.Get().z = id.x;
    row.OutputComplete();
}

[Shader("node")]
[NodeLaunch("broadcasting")]
[NodeMaxDispatchGrid(65535,1,1)]
[numthreads(1,1,1)]
void DukkanLines(DispatchNodeInputRecord<DukkanRows> input,
                 [MaxRecords(1)] NodeOutput<DukkanWork> DukkanKernel,
                 uint3 id : SV_GroupID)
{
    ThreadNodeOutputRecords<DukkanWork> work = DukkanKernel.GetThreadNodeOutputRecords(1);
    work.Get().grid = input.Get().width;
    work.Get().yz = uint2(id.x, input.Get().z);
    work.OutputComplete();
}
