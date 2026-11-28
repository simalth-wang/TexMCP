# 引擎通道打包约定

同一个"金属粗糙度"数据，不同引擎吃不同的 packing。导错通道，材质会变得像塑料或者像镜子。

## 打包对照表

| 约定 | R | G | B | A | 用于 |
| --- | --- | --- | --- | --- | --- |
| ORM | Occlusion | Roughness | Metallic | — | UE5 常用 |
| RMA | Roughness | Metallic | AO | — | 部分老管线 |
| glTF metallicRoughness | — | Roughness | Metallic | — | glTF / 三方资产 |
| Unity HDRP MaskMap | Metallic | AO | Detail mask | Smoothness (= 1 - Roughness) | HDRP/Lit |
| Unity URP | Metallic (R) | — | — | Smoothness (A) | URP/Lit 用 Metallic-Smoothness |

注意两处反直觉的地方：Unity 存的是 **smoothness**（粗糙度的反），glTF 把 roughness 放 **G** 而不是 R。这两点是最常见的导出错误来源。

## 命名

推荐 `<asset>_<channel>_<分辨率>.<ext>`，例如 `brick_red_basecolor_2048.png`、`brick_red_normal_2048.png`。引擎导入靠后缀识别（UE 的 `_N`、`_ORM`，Unity 的 `_MaskMap`），后缀写错会导致法线被当颜色图导入。

## 位深与格式

- base color / normal / roughness：8 bit PNG 足够。PNG 无损、带 alpha、体积可控。
- height：需要平滑梯度时用 16 bit。8 bit 会出现阶梯（banding），派生 normal 时变成等距环。
- 不要用 JPG 存 normal / roughness。块状压缩在法线上表现为方块凹凸，在粗糙度上表现为色块。

## sRGB 标记

导出时必须在文件元数据里写正确的色彩空间标记，或者按引擎的导入设置手动指定。`_basecolor` / `_emissive` 是 sRGB；`_normal` / `_roughness` / `_metallic` / `_ao` / `_height` 是 linear。批量导入时按后缀批量改，不要逐张点。
