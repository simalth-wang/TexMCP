# 精细编辑：区域、笔刷、alpha、光感

到这一步，材质已经"存在"了，剩下的是修 —— 修一个角落、补一道划痕、把过曝拉回来。
五个工具全部本地执行，没有一个是"整张重生成"。

| 工具 | 粒度 | 是否写候选 |
|---|---|---|
| `sample_texture` | 区域统计 / 直方图 | 否（只读） |
| `adjust_regions` | 区域蒙版调色 | 是 |
| `brush_paint` | 折线笔刷 | 是 |
| `edit_alpha` | 整张 alpha | 是 |
| `tune_response` | 整张光感 | 是 |

## 先量再调

`sample_texture` 返回每个区域的 `mean_rgb / mean_luma / std_luma / min / max`，加全图 16 桶亮度直方图。
判读方式：

- `std_luma < 0.05`：这块几乎是平的，没有信息，别在这里加对比；
- `mean_luma > 0.85`：接近过曝，先压高光再加细节；
- 直方图峰值贴 15/16 桶：整张偏亮，`tune_response` 的 `exposure` 往下走 0.3 再验。

## 区域调色

参数：`brightness`（曝光档）、`contrast`、`saturation`、`temperature`、`gamma`、`highlights`、`shadows`。
蒙版 `rect` / `ellipse`，`feather` 是羽化占半宽比例，0.4 是默认过渡。

关键点：**中心坐标可以越界（0.98、1.02 都行），蒙版按周期环绕**。
所以一块"右下角泛黄"可以自然接到左边缘，不需要画两次。

实操区间：

- 局部压暗做污渍底：`brightness -0.3 ~ -0.5`，`feather 0.5`；
- 角落泛黄：`temperature +0.3`、`brightness -0.1`、`saturation +0.2`；
- 折痕阴影：`shadows -0.4` 配窄长 rect，`rotation_deg` 贴着折线角度。

## 笔刷

一个 stroke = 归一化折线 + 直径（占短边比例）+ 颜色 + 透明度 + 硬度 + 混合模式。
单点就是一个圆点。距离按环绕算，跨边缘的笔画两侧连续。

用法：

- 细划痕：`width 0.01–0.02`、`hardness 0.8`、`opacity 0.3`、`blend multiply`；
- 织物高光：`width 0.15`、`hardness 0.2`、`opacity 0.4`、`blend screen`，颜色取比底色亮 8–12%；
- 手绘小纹样：多段折线，`hardness 0.5`，配合 `rotation` 不用管，直接在点里排。

笔刷不是矢量：它作用在已有像素上，所以尺寸受贴图分辨率限制，1024 上画 2px 的线已经是极限。

## alpha

三种来源：

- `luma`：亮度当遮罩。深色污渍 → 半透明，最常用；
- `color`：指定底色（默认白）的距离抠，等价于"自动去背景"，比 matte 更粗暴但快；
- `existing`：在已有 alpha 上再加工（反转、gamma、阈值）。

配合 `gamma > 1` 收边、`threshold` 二值化。用于生成 opacity 贴图，或把污渍层做成可复用的前景。

## 全局光感

`tune_response` 在线性空间算：`exposure` 是档数（+0.3 一档），`contrast` 绕中灰，
`temperature` 只动 R/B，`highlights / shadows` 按亮度加权，`gamma` 最后一步。

排查顺序：先 `exposure` 定整体，再 `highlights` 收过曝，再 `contrast` 定层次，
最后 `saturation / temperature` 定色。一次只改一个，改完 `sample_texture` 复核均值。

## 一条"修材质"的典型顺序

1. `sample_texture` 量四角与中心；
2. `adjust_regions` 把偏亮/偏色的角落拉回；
3. `brush_paint` 补 2–4 道划痕、一层高光；
4. `edit_alpha` 出 opacity（需要时）；
5. `tune_response` 统一光感；
6. `material_ball` 看球面，`inspect_texture` 看接缝与 alpha。

点算子不改变邻域关系，所以任何一步都不会引入新接缝 —— 唯一可能破缝的是笔刷跨边时
`width` 大于边界留白，此时两侧都会画到，视觉上仍然连续。
