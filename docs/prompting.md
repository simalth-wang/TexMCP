# 材质 prompt 写法

生图模型对"材质"的理解来自照片，不来自渲染术语。写 prompt 的目标是让模型以为在拍一张表面微距特写。

## 结构

```
[材质本体] + [表面状态] + [光照条件] + [拍摄约束]
```

- 材质本体：`aged brass`、`weathered oak plank`、`hand-thrown ceramic`、`cold-rolled steel`。用具体的工业/工艺名，比 `metal`、`wood` 更准。
- 表面状态：氧化、划痕、油渍、掉漆、指纹、水痕、霉斑、纤维起伏。**状态词决定可信度**，光有材质名只会出一张干净到假的图。
- 光照条件：要中性平光。`flat even lighting`、`diffuse studio light`、`no cast shadows`。避免 `dramatic lighting` / `rim light`，阴影会烘进贴图，平铺后出现固定暗斑。
- 拍摄约束：`top-down macro photo`、`orthographic`、`fills the entire frame`、`seamless tileable texture`。

## 必须写进去的负向约束

```
no perspective, no vignetting, no depth of field, no text, no watermark,
no visible seams, no objects, no reflections of the environment
```

透视、暗角、景深、环境反射，这四样是贴图杀手。它们让图"好看"但不可用。

## 尺度提示

贴图没有绝对尺度，只有相对频率。用 `fine grain` / `coarse gravel` / `large plank` 这类词锚定纹理频率，比写 `4K` 有用。同一材质要出多个尺度版本时，改这一个词即可，别重写整段 prompt。

## 平铺表达

`seamless tileable` 有效但不总是可靠。更硬的办法是在 prompt 里指定 `repeating pattern aligned to a grid`，然后靠后处理修缝（见 `tiling` 文档）。

## 常见错误

| 写法 | 问题 |
| --- | --- |
| `realistic metal texture` | 太抽象，模型自由发挥，风格随机 |
| `shiny metal` | 高光被烘进 base color，命中率低 |
| `4K high resolution texture` | 分辨率是参数不是 prompt，纯噪音 |
| `PBR material, roughness 0.3` | 模型不懂数值，反而可能画出数字 |
| 一段长描述 + 五个形容词堆叠 | 主体被稀释，出图杂 |
