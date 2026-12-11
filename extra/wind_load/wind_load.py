import time
print('Ветровая нагрузка', time.strftime("%Y-%m-%d_%H:%M:%S"))
import streamlit as st
import numpy as np
import pandas as pd
import math
import re
import os
import sys
cur_dir = os.path.dirname(__file__) + '\\'
if cur_dir not in sys.path:
    sys.path.append(cur_dir)

from streamlit import session_state as ss

def clear_cache():
    keys = list(ss.keys())
    for key in keys:
        if key == 'firs_page': pass
        else: st.session_state.pop(key)

if st.button(':back: Вернуться к списку расчетов'):
    clear_cache()
    st.switch_page(ss['firs_page'])


def is_number(s):
    try:
        float(s)
        return True
    except ValueError:
        return False


##Расчет ветровой нагрузки

def return_ze (stype, h, d, z):
    '''Функция возвращает эквивалентную высоту
    в соответствии с СП 20.13330'''
    if stype == 0: return z
    else:
        if h <= d: return h
        if d < h <= 2*d:
            if z >= h - d: return h
            if 0 <= z < h-d: return d
            else: return z
        if h > 2*d:
            if z >= h - d: return h
            if d < z < h - d: return z
            if 0 <= z <= d: return d
            else: return z
        else: return z

def return_k (alpha, k10, k0, ze):
    '''Функция возвращает значение коэффициента
    ветрового давления в зависимости от эквивалентной высоты ze'''
    if ze < 10: return k0
    else: return k10*(ze/10)**(2*alpha)


def return_k_cons (mest):
    '''Функция, в зависимости от типа местности возвращает
    значение k при ze<10, а также значения
    k0, alpha, k10, dzeta10 для формульного расчета
    коэффициента ветрового давления'''
    if mest == 'A': return 0.75, 0.15, 1.0, 0.76
    if mest == 'B': return 0.5, 0.2, 0.65, 1.06
    if mest == 'C': return 0.4, 0.25, 0.4, 1.78
    else: return 0, 0, 0, 0

def return_w0 (place):
    '''Функция возвращае нормативное значение ветрового давления
    в зависимости от ветрового района'''
    if place == 'Ia': return 0.17
    if place == 'I': return 0.23
    if place == 'II': return 0.3
    if place == 'III': return 0.38
    if place == 'IV': return 0.48
    if place == 'V': return 0.6
    if place == 'VI': return 0.73
    if place == 'VII': return 0.85
    else: return 0

def wind_load_arr (stype, h, d, s, mest, place):
    '''stype (0 или 1) - тип сооружения. Башенное (0) или здание (1);
    h - высота здания в м;
    d - размер здания в направлении, перпендикулярном расчетному направлению ветра, м;
    s - шаг вычисления по высоте, м.
    mest - тип местности A, B, C;
    place - ветровой район Ia, I, II, III, IV, V, VI, VII'''



    z_arr = [] #Массив высот, на которых вычисляем
    w_arr = [] #Массив нормативного значения ветрового давления
    k_arr = [] #Массив
    nz = math.floor(h//s) #Число отметок, на которых вычисляем давление
    for i in range(nz+1):
        z_arr.append(round(i*s,2))
    if z_arr[-1] != h:
        z_arr.append(h) #Если последняя отметка не равна высоте, добавляем высоту

    w0 = return_w0(place) #Нормативное значение ветрового давления
    k0, alpha, k10, dzeta10 = return_k_cons(mest) #Константы для коэффициента высоты
    #k = return_k(alpha, k10, dzeta10, k0, 100)
    ze_arr = []
    for z in z_arr:
        ze = return_ze(stype, h, d, z)
        ze_arr.append(ze)
        k = return_k(alpha, k10, k0, ze)
        k_arr.append(k)
        w_arr.append(w0*return_k(alpha, k10, k0, ze))
    ret_arr = [[i,j,k] for i,j,k in zip(z_arr, k_arr, w_arr)]
    #print(zee)
    #print(w_arr)
    #print(k_arr)
    #print(ret_arr)
    return z_arr, w_arr, ze_arr



def integrate(f, a, b, dx=0.01):
    #Численное интегрирование функции
    L = b - a #Длина участка интегрирования
    npts = round(L/dx) + 1 #Число точек интегрирования
    dx = L/npts #Уточненый шаг интегрирования
    #Массив точек интегрирования
    x_arr = [a + i*dx for i in range(npts+1)]
    A = 0
    for i in range(npts):
        A += 0.5*dx*(f(x_arr[i]) + f(x_arr[i+1]))
    return A


def prepare_floors (string):
    '''Функция подготавливает строку с этажами.
    Выводит высоты этажей и отметки.
    '''

    while '  ' in string:
        string = string.replace('  ', ' ')
    tmp = re.split(';|,| |\t', string)
    floors, z = [], [0.0]
    for floor in tmp:
        if floor != '' and '#' not in floor:
            floors.append(floor)
        if '#' in floor:
            h, n = floor.split('#')
            if is_number(n):
                n = math.floor(float(n))
            for i in range(n):
                floors.append(h)
    for i in range(len(floors)):
        if is_number(floors[i]):
            floors[i] = float(floors[i])
        z.append(z[-1] + floors[i])
        z[i+1] = round(z[i+1], 2)
    return floors, z

#Линейная интерполяция по точкам
def linear_dia (x, dia_points):
    '''Линейная интерполяция по точкам.
    x - уровень деформации;
    dia_point - матрица диаграммы в формате (матрица из n строк и 2 столбцов) [[e1, s1], [ei, si], ... , [en, sn]],
    где si - напряжение, ei соответствующая данному напряжению деформация.
    Точки диаграммы должны быть отсортированы от минимальной (сжатие) до максимальной (растяжение) деформации'''
    def l_interp1(x1, y1, x2, y2, x):
        '''Функция линейной интерполяции в точке x между точками 1 и 2.
        x1, y1 = точка 1; x2, y2 = точка 2'''
        if (x2 - x1) != 0.0:
            return y1 + (x - x1) * ((y2 - y1)/(x2 - x1))
        else: return y1
    #Определяем максимальную и минимальную деформацию
    min_e, max_e = dia_points[0,0], dia_points[-1,0]
    #Создаем в памяти переменную для напряжения
    s = 0.0
    #Если деформации превышают предельные значения, возвращаем нулевое напряжение и секущий модуль
    if x<min_e or x>max_e: return 0.0
    #Иначе ищем ближайшую точку диаграммы, превышающую заданную деформацию
    else:
        idx = 1
        #Увеличиваем счетчик пока не дойдем до нужной точки
        while dia_points[idx, 0] < x: idx = idx + 1
        #После нахождения выводим линейную интерполяцию
        s = l_interp1(dia_points[idx-1, 0], dia_points[idx-1, 1], dia_points[idx, 0], dia_points[idx, 1], x)
    return s

def wind_func (z, points_wind):
    return linear_dia(z, points_wind)


st.header('Расчет ветровой нагрузки')
gz = 9.80665
gz1 = 10.0
cols = st.columns([1,1,1,0.7,0.7,1])
stype = cols[0].selectbox('Тип', options=['Башня', 'Здание'], index=1)
if stype == 'Башня': stype = 0
if stype == 'Здание': stype = 1
place = cols[1].selectbox('Район', options=['I', 'Ia', 'II', 'III', 'IV', 'V', 'VI', 'VII'], index=0)
mest = cols[2].selectbox('Местность', options=['A', 'B', 'C'], index=1)
gammaf = cols[3].number_input('$\\gamma_f$', value=1.4, help = 'Коэффициент надежности по нагрузке. При необходимости с учетом ответственности')
c = cols[4].number_input('$c$', value=1.3, help = 'Аэродинамический коэффициенты. Если прикладываете ветер без разделения наветренная-подветренная сторона, то 0.8+0.5=1.3')
units1 = cols[5].selectbox('Единицы', options=['тс', 'кН'], index=0)
if units1 == 'тс': units = 1/gz
if units1 == 'кН': units = 1
cols = st.columns([1,1,3,1])
Lx = cols[0].number_input('$L_x, м$', value=40.0, help='Размер здания вдоль оси $x$')
Ly = cols[1].number_input('$L_y, м$', value=20.0, help='Размер здания вдоль оси $y$')
h_floors = cols[2].text_input('Высоты этажей', value='5.5, 3.6, 3#15, 4.2', help='Выстота в м. Вводится начиная с первого. Разделитель запятая. Для 15-ти типовых этажей высотой 3м вводит 3#15')
underground = cols[3].number_input('$Подземн., м$', value=8.5, help='Высота подземной части, м. Высота подземной части добавляется к плечу при расчете опрокидывающего момента')
floors, z = prepare_floors(h_floors)
#Высота здания (самая верхняя отметка)
h = z[-1]
st.write('Отметки этажей: ' + str(z))
s = 0.2 #Шаг разбивки по высоте
#Константы для ветровой нагрузки
w0 = return_w0(place)
k0, alpha, k10, dzeta10 = return_k_cons(mest)
string = 'Выбраны следующие параметры: $w_0 =' + str(round(w0*units, 4)) + str(units1) + '/м^2; \\quad '
string += 'k_{10} = ' + str(k10) + '; \\quad \\alpha = ' + str(alpha)
string += '$.'
st.write(string)
#st.write(k0, alpha, k10, dzeta10)
#Генерация ветровой нагрузки
rez_wind_x = wind_load_arr(stype, h, Ly, s, mest, place)
rez_wind_y = wind_load_arr(stype, h, Lx, s, mest, place)
#Точки для построения линейной функции
points_wind_x = [[a, b] for (a, b) in zip(rez_wind_x[0], rez_wind_x[1])]
ze_x = []
for z0 in z:
    ze_x.append(return_ze (stype, h, Ly, z0))
points_wind_x = np.array(points_wind_x)
points_wind_y = [[a, b] for (a, b) in zip(rez_wind_y[0], rez_wind_y[1])]
points_wind_y = np.array(points_wind_y)
ze_y = []
for z0 in z:
    ze_y.append(return_ze (stype, h, Lx, z0))
#st.write(ze_y)
#Функция ветрового давления в зависимости от z
def wind_func_x (z):
    return wind_func(z, points_wind_x)
def wind_func_moment_y (z):
    return wind_func(z, points_wind_x)*z
def wind_func_y (z):
    return wind_func(z, points_wind_y)
def wind_func_moment_x (z):
    return wind_func(z, points_wind_y)*z
full_pressure_x = integrate(wind_func_x, 0, h, s)*Ly*gammaf*c*units
full_pressure_y = integrate(wind_func_y, 0, h, s)*Lx*gammaf*c*units
#full_moment_x = integrate(wind_func_moment_x, 0, h, s)*Lx*gammaf*c*units
#full_moment_y = integrate(wind_func_moment_y, 0, h, s)*Ly*gammaf*c*units
string = 'Равнодействущая в направлении $x$, $Q_x = ' + str(round(full_pressure_x,1)) + units1  + '$ '
string += '; в направлении $y$, $Q_y = ' + str(round(full_pressure_y,1)) + units1 + '$ ' + '.'
st.write(string)
#st.write(full_moment_y, full_moment_x)
#st.write([full_pressure_x, full_pressure_y])
Qx_arr, Qy_arr = [0.0], [0.0]
h_arr = [0.0]
Qx_arr.append(integrate(wind_func_x, 0, z[1] + (z[2] - z[1])/2, s))
Qy_arr.append(integrate(wind_func_y, 0, z[1] + (z[2] - z[1])/2, s))
h_arr.append(z[1] + (z[2] - z[1])/2)
for i in range(2, len(z)-1):
    left = z[i] - (z[i] - z[i-1])/2
    right = z[i] + (z[i+1] - z[i])/2
    h_arr.append(right-left)
    Q = integrate(wind_func_x, left, right, s)
    Qx_arr.append(Q)
    Q = integrate(wind_func_y, left, right, s)
    Qy_arr.append(Q)
left = z[-2] + 0.5*(z[-1] - z[-2])
right = z[-1]
h_arr.append(right-left)
Qx_arr.append(integrate(wind_func_x,  left, right, s))
Qy_arr.append(integrate(wind_func_y,  left, right, s))
#aa = [[a1, a2*gammaf*c*units] for (a1, a2) in zip(z, Qx_arr)]
#bb = [[a1, a2*gammaf*c*units] for (a1, a2) in zip(z, Qy_arr)]
#st.write(np.array(aa))
#st.write(np.array(bb))
Qx_normative = [i*c*units for i in Qx_arr]
Qy_normative = [i*c*units for i in Qy_arr]
Qx_design = [i*gammaf*c*units for i in Qx_arr]
Qy_design = [i*gammaf*c*units for i in Qy_arr]

px_normative = [wind_func_x(i)*c*units for i in z]
py_normative = [wind_func_y(i)*c*units for i in z]
kx = [return_k(alpha, k10, k0, i) for i in ze_x]

px_design = [wind_func_x(i)*c*gammaf*units for i in z]
py_design = [wind_func_y(i)*c*gammaf*units for i in z]
ky = [return_k(alpha, k10, k0, i) for i in ze_y]

My = sum([(a1+underground)*a2*gammaf*c*units*Ly for (a1, a2) in zip(z, Qx_arr)])
Mx = sum([(a1+underground)*a2*gammaf*c*units*Lx for (a1, a2) in zip(z, Qy_arr)])
string = 'Опрокидывающий момент от ветровых нагрузок в направлении оси $x$, $M_y = ' + str(round(My,1)) + units1
string += 'м$ ; в направлении $y$, $M_x = ' + str(round(Mx,1)) + units1 + 'м $ .'
st.write(string)

column_rez_config = {
    'z': st.column_config.NumberColumn('z, м', help='Отметка', format='%.2f'),
    'h': st.column_config.NumberColumn('h, м', help='Высота, с которой собирается нагрузка', format='%.2f'),
    'zex': st.column_config.NumberColumn('zex, м', help='Эквивалентная высота для данной отметки при расчете нагрузки в направлении оси x', format='%.3f'),
    'zey': st.column_config.NumberColumn('zey, м', help='Эквивалентная высота для данной отметки при расчете нагрузки в направлении оси y', format='%.3f'),
    'kx': st.column_config.NumberColumn('kx(zex)', help='Коэффициент, учитывающий изменение ветрового давления для заданной высоты ze при расчете нагрузки в направлении оси x', format='%.3f'),
    'ky': st.column_config.NumberColumn('ky(zey)', help='Коэффициент, учитывающий изменение ветрового давления для заданной высоты ze при расчете нагрузки в направлении оси y', format='%.3f'),
    'wx': st.column_config.NumberColumn('wx, ' + str(units1) +'/м2',
                                        help='Расчетное значение средней составляющей ветрового давления для заданной высоты ze при расчете нагрузки в направлении оси x. $w_x = w_0 \\cdot k_x(z_{e,x}) \\cdot c \\cdot \\gamma_f$',
                                        format='%.3f'),
    'wy': st.column_config.NumberColumn('wy, ' + str(units1) +'/м2',
                                        help='Расчетное значение средней составляющей ветрового давления для заданной высоты ze при расчете нагрузки в направлении оси y. $w_y = w_0 \\cdot k_y(z_{e,y}) \\cdot c \\cdot \\gamma_f$',
                                        format='%.3f'),
    'Qx': st.column_config.NumberColumn('Qx, ' + str(units1) +'/м',
                                        help='Расчетное значение линейной нагрузки, прикладываемой к плите на отметке z в направлении оси x, $Q_x = w_x \\cdot h$',
                                        format='%.3f'),
    'Qy': st.column_config.NumberColumn('Qy, ' + str(units1) +'/м',
                                        help='Расчетное значение линейной нагрузки, прикладываемой к плите на отметке z в направлении оси y, $Q_y = w_y \\cdot h$',
                                        format='%.3f'),
    }


result = pd.DataFrame()
result['z'] = z
result['h'] = h_arr
result['zex'] = ze_x
result['kx'] = kx
#result['wxn'] = px_normative
#result['Qxn'] = Qx_normative
result['wx'] = px_design
result['Qx'] = Qx_design

result['zey'] = ze_y
result['ky'] = ky
#result['wyn'] = py_normative
#result['Qyn'] = Qy_normative
result['wy'] = py_design
result['Qy'] = Qy_design
st.dataframe(result,hide_index=True, width='stretch', column_config = column_rez_config)




import plotly.graph_objects as go
from plotly.subplots import make_subplots

fig = make_subplots(rows = 1,cols = 4, subplot_titles=['Давление w, ' +str(units1) +'/м2', 'Нагрузка Q, '+str(units1) +'/м', 'k(ze)', 'Экв. высота ze'])
#fig.add_trace(go.Scatter(y=z, x=px_normative, name = 'wxn', line=dict(color = 'red')),row = 1,col = 1)
#fig.add_trace(go.Scatter(y=z, x=py_normative, name = 'wyn', line=dict(color = 'blue')),row = 1,col = 1)
fig.add_trace(go.Scatter(y=z, x=px_design, name = 'wx', line=dict(color = 'red')),row = 1,col = 1)
fig.add_trace(go.Scatter(y=z, x=py_design, name = 'wy', line=dict(color = 'blue')),row = 1,col = 1)
fig.add_trace(go.Scatter(y=z, x=kx, name = 'kx', line=dict(color = 'red')),row = 1,col = 3)
fig.add_trace(go.Scatter(y=z, x=ky, name = 'ky', line=dict(color = 'blue')),row = 1,col = 3)
fig.add_trace(go.Scatter(y=z, x=ze_x, name = 'zex', line=dict(color = 'red')),row = 1,col = 4)
fig.add_trace(go.Scatter(y=z, x=ze_y, name = 'zey', line=dict(color = 'blue')),row = 1,col = 4)
fig.add_trace(go.Scatter(y=z, x=Qx_design, name = 'Qx', mode='markers', marker=dict(color = 'red')),row = 1,col = 2)
fig.add_trace(go.Scatter(y=z, x=Qy_design, name = 'Qy', mode='markers', marker=dict(color = 'blue')),row = 1,col = 2)
#fig.update_xaxes(tickangle=-90)
fig.update_layout(height=800)
st.plotly_chart(fig)

#st.write(0.65*(20/10)**(2*0.2))
