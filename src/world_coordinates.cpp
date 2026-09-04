#include "world_coordinates.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <stdexcept>

namespace jord {
namespace {

double length(Vec3d value)
{
    return std::sqrt(value.x * value.x + value.y * value.y + value.z * value.z);
}

double minimum_axis_distance(double point, double minimum, double maximum)
{
    if (point < minimum) {
        return minimum - point;
    }
    if (point > maximum) {
        return point - maximum;
    }
    return 0.0;
}

}

WorldCoordinateSystem::WorldCoordinateSystem(double planet_radius)
    : planet_radius_(planet_radius)
{
    if (!std::isfinite(planet_radius_) || planet_radius_ <= 0.0) {
        throw std::invalid_argument("Planet radius must be finite and positive");
    }
}

Vec3d WorldCoordinateSystem::map(HorizontalAnchor anchor, Vec3d logical_point) const
{
    const double qx = logical_point.x - anchor.x;
    const double qz = logical_point.z - anchor.z;
    const double surface_distance = std::hypot(qx, qz);
    if (surface_distance == 0.0) {
        return {0.0, logical_point.y, 0.0};
    }

    const double theta = surface_distance / planet_radius_;
    const double sine = std::sin(theta);
    const double cosine = std::cos(theta);
    const double horizontal_radius = (planet_radius_ + logical_point.y) * sine;
    const double direction_x = qx / surface_distance;
    const double direction_z = qz / surface_distance;
    const double half_angle_sine = std::sin(theta * 0.5);
    return {
        direction_x * horizontal_radius,
        -2.0 * planet_radius_ * half_angle_sine * half_angle_sine
            + logical_point.y * cosine,
        direction_z * horizontal_radius,
    };
}

TangentFrame WorldCoordinateSystem::tangent_frame(HorizontalAnchor anchor,
                                                   Vec3d logical_centre) const
{
    const double qx = logical_centre.x - anchor.x;
    const double qz = logical_centre.z - anchor.z;
    const double surface_distance = std::hypot(qx, qz);
    if (surface_distance == 0.0) {
        return {
            .centre = map(anchor, logical_centre),
            .x_axis = {1.0, 0.0, 0.0},
            .y_axis = {0.0, 1.0, 0.0},
            .z_axis = {0.0, 0.0, 1.0},
        };
    }

    const double direction_x = qx / surface_distance;
    const double direction_z = qz / surface_distance;
    const double theta = surface_distance / planet_radius_;
    const double sine = std::sin(theta);
    const double cosine = std::cos(theta);
    const Vec3d radial_tangent{direction_x * cosine, -sine, direction_z * cosine};
    const Vec3d circumferential{-direction_z, 0.0, direction_x};
    const Vec3d normal{direction_x * sine, cosine, direction_z * sine};

    return {
        .centre = map(anchor, logical_centre),
        .x_axis = {
            direction_x * radial_tangent.x - direction_z * circumferential.x,
            direction_x * radial_tangent.y - direction_z * circumferential.y,
            direction_x * radial_tangent.z - direction_z * circumferential.z,
        },
        .y_axis = normal,
        .z_axis = {
            direction_z * radial_tangent.x + direction_x * circumferential.x,
            direction_z * radial_tangent.y + direction_x * circumferential.y,
            direction_z * radial_tangent.z + direction_x * circumferential.z,
        },
    };
}

OrientedBrick WorldCoordinateSystem::orient_brick(HorizontalAnchor anchor,
                                                   LogicalBounds logical_bounds) const
{
    const Vec3d half_extent = (logical_bounds.maximum - logical_bounds.minimum) * 0.5;
    const Vec3d centre = (logical_bounds.minimum + logical_bounds.maximum) * 0.5;
    const double horizontal_radius = std::hypot(half_extent.x, half_extent.z);
    const double half_angle_sine = std::sin(horizontal_radius / (2.0 * planet_radius_));
    const double surface_sag = 2.0 * planet_radius_ * half_angle_sine * half_angle_sine;
    const double normal_rotation = std::abs(half_extent.y)
        * std::sin(horizontal_radius / planet_radius_);
    return {
        .frame = tangent_frame(anchor, centre),
        .half_extent = half_extent,
        .curvature_error = surface_sag + normal_rotation,
    };
}

CurvedBounds WorldCoordinateSystem::conservative_bounds(HorizontalAnchor anchor,
                                                         LogicalBounds logical_bounds) const
{
    const Vec3d logical_centre = (logical_bounds.minimum + logical_bounds.maximum) * 0.5;
    const Vec3d logical_half_extent =
        (logical_bounds.maximum - logical_bounds.minimum) * 0.5;
    const double maximum_height = std::max(logical_bounds.maximum.y, 0.0);
    const double stretch = 1.0 + maximum_height / planet_radius_;
    const double radius = length(logical_half_extent) * stretch;
    const Vec3d curved_centre = map(anchor, logical_centre);
    const Vec3d extent{radius, radius, radius};
    return {
        .minimum = curved_centre - extent,
        .maximum = curved_centre + extent,
    };
}

double WorldCoordinateSystem::horizon_angle(double elevation) const
{
    if (elevation <= 0.0) {
        return 0.0;
    }
    return std::acos(planet_radius_ / (planet_radius_ + elevation));
}

double WorldCoordinateSystem::visible_surface_radius(double observer_elevation,
                                                     double surface_elevation) const
{
    return planet_radius_
        * (horizon_angle(observer_elevation) + horizon_angle(surface_elevation));
}

bool WorldCoordinateSystem::might_be_visible(HorizontalAnchor anchor,
                                              double camera_height,
                                              LogicalBounds node_bounds,
                                              double conservative_angular_margin) const
{
    if (camera_height < 0.0 || node_bounds.maximum.y < 0.0) {
        return true;
    }

    const double dx = minimum_axis_distance(
        anchor.x, node_bounds.minimum.x, node_bounds.maximum.x);
    const double dz = minimum_axis_distance(
        anchor.z, node_bounds.minimum.z, node_bounds.maximum.z);
    const double separation = std::hypot(dx, dz);
    const double visible_radius = visible_surface_radius(
        camera_height, node_bounds.maximum.y);
    const double conservative_margin = planet_radius_
        * std::max(conservative_angular_margin, 0.0);
    return separation <= visible_radius + conservative_margin;
}

}
