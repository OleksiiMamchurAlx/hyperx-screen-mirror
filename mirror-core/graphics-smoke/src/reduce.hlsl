Texture2D<float4> captured : register(t0);
RWTexture2D<float4> palette : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 index : SV_DispatchThreadID)
{
    uint gridWidth, gridHeight;
    palette.GetDimensions(gridWidth, gridHeight);
    if (index.x >= gridWidth || index.y >= gridHeight)
        return;

    uint inputWidth, inputHeight;
    captured.GetDimensions(inputWidth, inputHeight);
    float2 inputSize = float2(inputWidth, inputHeight);
    float2 gridSize = float2(gridWidth, gridHeight);
    float3 sum = 0.0;
    [unroll]
    for (uint row = 0; row < 3; ++row)
    {
        [unroll]
        for (uint col = 0; col < 3; ++col)
        {
            float2 subcell = (float2(col, row) + 0.5) / 3.0;
            int2 xy = int2((float2(index.xy) + subcell) * inputSize / gridSize);
            sum += captured.Load(int3(xy, 0)).rgb;
        }
    }
    palette[index.xy] = float4(sum / 9.0, 1.0);
}
