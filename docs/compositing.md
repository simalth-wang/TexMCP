# 合成层：抠图、叠加、织纹、材质球

前面几步解决的是"有一张像样的底图"。这一层解决的是**材质**：把缺的东西一块块补上去，
而不是重新生成一张"看起来差不多"的图。

四个工具全部本地执行，不需要生图 API：

| 工具 | 作用 | 输入 | 输出 |
|---|---|---|---|
| `matte_extract` | 抠图 / 去背景 | 生成图（霉斑、贴花、印花） | 透明 PNG 中间层（`layers/`） |
| `place_overlays` | 叠加小层 | 底图候选 + 多个贴花 | 新候选（记血缘） |
| `fabric_weave` | 织纹（经纬交错） | 底图候选 | 新候选 |
| `material_ball` | 材质球预览 | 候选（+ 可选高度图） | `preview/ball-*.png`，只读不改材质 |

## 抠图

算法三步：估计背景（四边中位数，或显式 `#RRGGBB`）→ 颜色距离生成软边 alpha → 腐蚀收边 + 去背景色溢出。

参数区间（实测可用）：

- `tolerance_low` 0.10–0.15：低于它完全透明；
- `tolerance_high` 0.30–0.45：高于它完全不透明，背景越花越往上调；
- `erode_px` 1–2：吃掉边缘残留的背景色；
- `despill` 保持 true，否则半透明边缘会发灰。

判断结果看两个数：`alpha_coverage > 0.85` 说明背景没抠干净，`< 0.02` 说明抠过头了。
背景本身是干净白/灰的生成图效果最好；照片级复杂背景不要指望它，直接让模型出透明底。

## 叠加

`place_overlays` 的核心不是"能贴图"，而是**坐标按周期取模**：

- `position` 可以写 0.98、-0.02 这种值，跨右边缘的贴花会同时出现在左边缘；
- 所以合成之后，平铺依然无缝，不需要事后修缝。

混合模式 `normal / multiply / screen / overlay / add`，`multiply` 适合污渍、霉斑（压暗不发光），
`screen` 适合高光、水痕。`color` 给贴花统一染色，同一张霉斑能染成不同年代的黄。

## 织纹

布料的结构就是经纬交错。`fabric_weave` 用正弦网格，图案分四种：

- `plain` 平纹：床单、棉布，格状明暗；
- `twill` 斜纹：牛仔，45° 脊线；
- `satin` 缎纹：长浮线，`sheen` 给到 0.35 以上才有缎面感；
- `herringbone` 人字纹：斜向按行翻转。

**周期数必须是整数**（`threads` 2–512），四个方向严格循环，所以叠加后接缝不受影响。
256 的贴图用 48–96；1024 用 128–256。强度 `strength` 0.08–0.15 是"看得出来但不抢结构"。

## 材质球

`material_ball` 把候选按球面 UV 打到球上，一盏主光 + Blinn-Phong 高光；
同时给 `height_candidate_id` 时，用高度梯度扰动法线，织物起伏会显出来。

判断标准：

- 高光位置是否跟着光源走、边缘是否自然；
- 布纹在球面上是否连续（球面极区压缩是正常的）；
- 如果是金属，`shininess` 40+ 还散，说明 roughness 太低或者底图本身太脏。

## 老床单的完整走法（一条命令链）

1. `project_create`：target=blender，resolution 1024，channels=[base_color, roughness, height]。
2. `draw_texture`：画底色 + 泛黄区块 + 折痕（矢量，尺寸可控）。
3. `fabric_weave`：plain，threads=160，strength=0.10，sheen=0.15。
4. `generate_texture`：prompt="mold stains on white background, top-down, flat light"，出 2–4 张霉斑。
5. `preview_texture` / 看图：挑一张形状合适的。
6. `matte_extract`：把选中的霉斑抠成透明层。
7. `place_overlays`：multiply，opacity 0.7–0.9，位置散在角落，一处一层。
8. `detail_texture`：grain 0.05、speckle 少量，补微观。
9. `material_ball`：看整块布在球上的光泽与起伏是否成立。
10. `accept_candidate` → `derive_texture_maps` → `export_texture_set`。

顺序原则：**结构 → 颜色 → 污渍/图案 → 微观 → 验收**。反过来做，污渍会被后加的织纹盖掉。
