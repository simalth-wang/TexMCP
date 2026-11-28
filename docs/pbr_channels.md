# PBR 通道语义与数值约定

## 通道清单

| 通道 | 内容 | 色彩空间 | 取值范围 | 说明 |
| --- | --- | --- | --- | --- |
| base color | 漫反射反照率 | **sRGB** | 0–255 | 不含高光、不含 AO、不含阴影 |
| normal | 切线空间法线 | **linear** | R,G ∈ [0,255] 映射 [-1,1]；B = 法线朝外 | 平坦处为 (128,128,255) |
| roughness | 粗糙度 | **linear** | 0 = 镜面，1 = 完全漫反射 | 不要画成灰度噪点图，要按微观起伏成片变化 |
| metallic | 金属度 | **linear** | 二值倾向：0 或 1 | 中间值只用于过渡边缘、脏污 |
| height / displacement | 高度 | linear | 灰度 | 生成 normal 的输入 |
| ambient occlusion | 环境遮蔽 | **linear** | 1 = 无遮蔽 | 只含微观缝隙，不含大尺度阴影 |
| opacity | 透明度 | linear | 1 = 不透明 | 只用在不透明/半透明混合材质 |
| emissive | 自发光 | sRGB | 0–255 | 黑底 = 不发光 |

## 三条最容易踩的规则

1. **色彩空间**：base color 与 emissive 存 sRGB；其余全部 linear。把 normal / roughness 存成 sRGB 会让数值被 gamma 掰弯，引擎里粗糙度整体偏亮。
2. **normal 的 Y 轴**：OpenGL 约定 +Y（Blender、glTF、Unity），DirectX 约定 -Y（UE、3ds Max 部分流程）。两者互为上下翻转，导错方向会出现"凹变凸"。工具里的 `y_flip` 就是干这个的。
3. **roughness / metallic 不要混进 base color**：很多"PBR 贴图包"是假 PBR，把高光画在颜色图上。这类图接进引擎调不动光照。

## 推荐派生顺序

```
源图（base color 或 height）
  ├─ height → normal（Sobel / 差分，strength 控制强度）
  ├─ base color → roughness（亮度反相关 + 局部方差）
  ├─ base color → metallic（按材质类别给阈值）
  └─ height → AO（凹处压暗，半径控制尺度）
```

height 是枢纽：有它就能派生 normal 和 AO。没有 height 时，先从 base color 估一个高度（luminance + 高频增强），再派生，效果比直接从颜色图算法线稳。

## 数值调试建议

- normal strength：0.6–1.2 是常见区间。超过 2 基本是"塑料泡泡"质感。
- AO 半径：按像素算，约为纹理特征的 1/8 边长。1024 图常用 32–64 px。
- roughness 对比：整体压平（contrast ≈ 0.3）比拉满更像真实材质，拉满会变成"脏金属"。
- metallic：非金属材质务必保持 0，混一点都会让高光变成金属反射，塑料立刻变铁。
